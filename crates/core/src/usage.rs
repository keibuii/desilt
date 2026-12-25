//! How many bytes a removal would really free.
//!
//! On APFS, clones and hard links share data, so adding up file sizes overstates the result.

use std::collections::HashMap;
use std::fmt;

/// A size in bytes, shown in decimal units as Finder does, but never rounded up: a size is
/// often a promise of what a removal frees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bytes(pub u64);

impl Bytes {
    fn plus(self, other: Bytes) -> Bytes {
        Bytes(self.0.saturating_add(other.0))
    }

    fn minus(self, other: Bytes) -> Bytes {
        Bytes(self.0.saturating_sub(other.0))
    }
}

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const WHOLE: [(u64, &str); 3] = [(1, "B"), (1_000, "KB"), (1_000_000, "MB")];
        for (size, unit) in WHOLE {
            let count = self.0 / size;
            if count < 1_000 {
                return write!(f, "{count} {unit}");
            }
        }
        let gigabyte_tenths = self.0 / 100_000_000;
        let (tenths, unit) = if gigabyte_tenths < 10_000 {
            (gigabyte_tenths, "GB")
        } else {
            (self.0 / 100_000_000_000, "TB")
        };
        write!(f, "{}.{} {unit}", tenths / 10, tenths % 10)
    }
}

/// The group of APFS clones that a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloneInfo {
    /// Shared by all files of the group.
    pub id: u64,
    /// How many files the group has on the whole volume.
    pub copies: u32,
}

/// What the file system says about one name of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileRecord {
    pub inode: u64,
    /// How many names the inode has on the whole volume.
    pub links: u32,
    pub allocated: Bytes,
    /// Bytes that no other file shares. `None` when the system could not tell.
    pub private: Option<Bytes>,
    pub clone: Option<CloneInfo>,
}

/// What removing the counted files would free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reclaimable {
    /// Never more than what is really freed.
    pub at_least: Bytes,
    /// `at_least` plus the data shared only among the counted files.
    pub likely: Bytes,
    /// Size of the files whose shared data is unknown.
    pub unmeasured: Bytes,
}

/// Collects file records and works out what removing all of them would free.
///
/// Only clone groups and hard-linked files are kept one by one, because a cache can hold
/// hundreds of thousands of files. So each name must be added exactly once, here or in a
/// merged `Usage`: a repeated name would pass for another copy or another hard link.
#[derive(Debug, Clone, Default)]
pub struct Usage {
    /// Files with a single name.
    single: Measured,
    single_allocated: Bytes,
    /// Single-name clones, by clone id.
    groups: HashMap<u64, CloneGroup>,
    /// Files with several names, by inode.
    linked: HashMap<u64, LinkedFile>,
}

impl Usage {
    /// Takes in one name of a file.
    pub fn add(&mut self, record: &FileRecord) {
        // A file cannot free more than it holds, whatever the system reports.
        let private = record.private.map(|private| private.min(record.allocated));
        let record = &FileRecord { private, ..*record };
        if record.links > 1 {
            self.add_linked(record.inode, LinkedFile::from(record));
            return;
        }
        self.single.count(record.allocated, record.private);
        self.single_allocated = self.single_allocated.plus(record.allocated);
        if let Some((id, group)) = clone_member(record.allocated, record.private, record.clone) {
            join(&mut self.groups, id, group);
        }
    }

    /// Takes in everything another `Usage` has seen.
    pub fn merge(&mut self, other: &Usage) {
        self.single.merge(other.single);
        self.single_allocated = self.single_allocated.plus(other.single_allocated);
        for (&id, &group) in &other.groups {
            join(&mut self.groups, id, group);
        }
        for (&inode, &file) in &other.linked {
            self.add_linked(inode, file);
        }
    }

    /// Returns what removing every added name would free.
    pub fn reclaimable(&self) -> Reclaimable {
        let mut measured = self.single;
        let mut linked_groups = HashMap::new();
        for file in self.linked.values() {
            // A name left outside keeps all the data alive, so such a file counts for
            // nothing, and neither can the group it belongs to.
            if !file.has_every_name() {
                mark_uncounted(&mut linked_groups, file.clone);
                continue;
            }
            measured.count(file.allocated, file.private);
            if let Some((id, group)) = clone_member(file.allocated, file.private, file.clone) {
                join(&mut linked_groups, id, group);
            }
        }
        let shared = self.shared_by_groups(linked_groups);
        Reclaimable {
            at_least: measured.at_least,
            likely: measured.at_least.plus(shared),
            unmeasured: measured.unmeasured,
        }
    }

    /// Returns what `du` would print: every clone in full and every inode once.
    pub fn allocated(&self) -> Bytes {
        let linked = self.linked.values().map(|file| file.allocated);
        linked.fold(self.single_allocated, Bytes::plus)
    }

    fn add_linked(&mut self, inode: u64, file: LinkedFile) {
        let Some(seen) = self.linked.get_mut(&inode) else {
            self.linked.insert(inode, file);
            return;
        };
        // `merge` forgets a disputed group, so both are marked while still known.
        if seen.clone != file.clone {
            mark_uncounted(&mut self.groups, seen.clone);
            mark_uncounted(&mut self.groups, file.clone);
        }
        seen.merge(file);
    }

    /// Sums the data that complete clone groups share. `linked_groups` holds the members
    /// with several names, which are only known to count once all records are in.
    fn shared_by_groups(&self, linked_groups: HashMap<u64, CloneGroup>) -> Bytes {
        let single_only = self
            .groups
            .iter()
            .filter(|(id, _)| !linked_groups.contains_key(id))
            .map(|(_, group)| group.shared());
        let with_linked = linked_groups.iter().map(|(id, &(mut group))| {
            if let Some(&single) = self.groups.get(id) {
                group.merge(single);
            }
            group.shared()
        });
        single_only
            .chain(with_linked)
            .fold(Bytes::default(), Bytes::plus)
    }
}

/// The running totals of files that are certain to count.
#[derive(Debug, Clone, Copy, Default)]
struct Measured {
    at_least: Bytes,
    unmeasured: Bytes,
}

impl Measured {
    fn count(&mut self, allocated: Bytes, private: Option<Bytes>) {
        match private {
            Some(private) => self.at_least = self.at_least.plus(private),
            None => self.unmeasured = self.unmeasured.plus(allocated),
        }
    }

    fn merge(&mut self, other: Measured) {
        self.at_least = self.at_least.plus(other.at_least);
        self.unmeasured = self.unmeasured.plus(other.unmeasured);
    }
}

/// The members of one clone group seen so far.
#[derive(Debug, Clone, Copy)]
struct CloneGroup {
    files: u32,
    copies: u32,
    /// The smallest size of any member.
    allocated: Bytes,
    private: Bytes,
    /// Some member does not count, so the shared data may survive.
    has_uncounted: bool,
}

impl CloneGroup {
    /// Marks a group without adding a member to it.
    const UNCOUNTED: CloneGroup = CloneGroup {
        files: 0,
        copies: 0,
        allocated: Bytes(u64::MAX),
        private: Bytes(0),
        has_uncounted: true,
    };

    // Taking the larger `copies` and the smaller size never overstates, and keeps the
    // result independent of the order of records that disagree.
    fn merge(&mut self, other: CloneGroup) {
        self.files = self.files.saturating_add(other.files);
        self.copies = self.copies.max(other.copies);
        self.allocated = self.allocated.min(other.allocated);
        self.private = self.private.plus(other.private);
        self.has_uncounted |= other.has_uncounted;
    }

    /// The data that only removing the whole group frees, beyond the private bytes.
    fn shared(&self) -> Bytes {
        if self.has_uncounted || self.files != self.copies {
            return Bytes::default();
        }
        self.allocated.minus(self.private)
    }
}

/// What one file adds to its clone group: itself, a mark when its shared data is unknown,
/// or `None` when it is in no shared group.
fn clone_member(
    allocated: Bytes,
    private: Option<Bytes>,
    clone: Option<CloneInfo>,
) -> Option<(u64, CloneGroup)> {
    let clone = clone?;
    let Some(private) = private else {
        return Some((clone.id, CloneGroup::UNCOUNTED));
    };
    let group = CloneGroup {
        files: 1,
        copies: clone.copies,
        allocated,
        private,
        has_uncounted: false,
    };
    (clone.copies > 1).then_some((clone.id, group))
}

fn mark_uncounted(groups: &mut HashMap<u64, CloneGroup>, clone: Option<CloneInfo>) {
    if let Some(clone) = clone {
        join(groups, clone.id, CloneGroup::UNCOUNTED);
    }
}

fn join(groups: &mut HashMap<u64, CloneGroup>, id: u64, group: CloneGroup) {
    groups
        .entry(id)
        .and_modify(|seen| seen.merge(group))
        .or_insert(group);
}

/// A file with several names, kept until it is known whether all of them were added.
#[derive(Debug, Clone, Copy)]
struct LinkedFile {
    names: u32,
    links: u32,
    allocated: Bytes,
    private: Option<Bytes>,
    clone: Option<CloneInfo>,
}

impl LinkedFile {
    fn from(record: &FileRecord) -> LinkedFile {
        LinkedFile {
            names: 1,
            links: record.links,
            allocated: record.allocated,
            private: record.private,
            clone: record.clone,
        }
    }

    // Where two names disagree, the answer that frees less wins.
    fn merge(&mut self, other: LinkedFile) {
        self.names = self.names.saturating_add(other.names);
        self.links = self.links.max(other.links);
        self.allocated = self.allocated.min(other.allocated);
        self.private = self.private.zip(other.private).map(|(a, b)| a.min(b));
        self.clone = self.clone.filter(|&clone| other.clone == Some(clone));
    }

    /// More names than links means the records cannot be trusted, so that fails too.
    fn has_every_name(&self) -> bool {
        self.names == self.links
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mb(n: u64) -> Bytes {
        Bytes(n * 1_000_000)
    }

    fn file(inode: u64, size: u64) -> FileRecord {
        FileRecord {
            inode,
            links: 1,
            allocated: mb(size),
            private: Some(mb(size)),
            clone: None,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one column of the measured table each"
    )]
    fn clone_of(id: u64, copies: u32, inode: u64, size: u64, private: u64) -> FileRecord {
        FileRecord {
            private: Some(mb(private)),
            clone: Some(CloneInfo { id, copies }),
            ..file(inode, size)
        }
    }

    fn linked(inode: u64, links: u32, size: u64) -> FileRecord {
        FileRecord {
            links,
            ..file(inode, size)
        }
    }

    fn usage_of(records: &[FileRecord]) -> Usage {
        let mut usage = Usage::default();
        for record in records {
            usage.add(record);
        }
        usage
    }

    fn reclaimable(at_least: u64, likely: u64, unmeasured: u64) -> Reclaimable {
        Reclaimable {
            at_least: mb(at_least),
            likely: mb(likely),
            unmeasured: mb(unmeasured),
        }
    }

    #[test]
    fn counts_a_plain_file_once() {
        let usage = usage_of(&[file(1, 100)]);
        assert_eq!(usage.reclaimable(), reclaimable(100, 100, 0));
    }

    #[test]
    fn counts_a_full_clone_group_only_as_likely() {
        let usage = usage_of(&[clone_of(7, 2, 1, 100, 0), clone_of(7, 2, 2, 100, 0)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 100, 0));
    }

    #[test]
    fn ignores_clones_with_a_copy_outside() {
        let usage = usage_of(&[clone_of(7, 3, 1, 100, 0), clone_of(7, 3, 2, 100, 0)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 0));
    }

    #[test]
    fn counts_only_private_bytes_of_an_edited_clone() {
        let usage = usage_of(&[clone_of(7, 1, 1, 100, 10)]);
        assert_eq!(usage.reclaimable(), reclaimable(10, 10, 0));
    }

    #[test]
    fn ignores_a_hard_link_with_a_name_outside() {
        let usage = usage_of(&[linked(1, 2, 100)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 0));
    }

    #[test]
    fn counts_a_complete_hard_link_once() {
        let usage = usage_of(&[linked(1, 2, 100), linked(1, 2, 100)]);
        assert_eq!(usage.reclaimable(), reclaimable(100, 100, 0));
    }

    #[test]
    fn treats_a_hard_linked_clone_as_one_copy() {
        let a = FileRecord {
            links: 2,
            ..clone_of(7, 2, 1, 100, 0)
        };
        let usage = usage_of(&[a, a, clone_of(7, 2, 2, 100, 0)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 100, 0));
    }

    #[test]
    fn merging_two_items_completes_a_shared_group() {
        let (mut a, mut b) = (Usage::default(), Usage::default());
        a.add(&clone_of(7, 2, 1, 100, 0));
        b.add(&clone_of(7, 2, 2, 100, 0));
        assert_eq!(a.reclaimable().likely, mb(0));
        a.merge(&b);
        assert_eq!(a.reclaimable().likely, mb(100));
    }

    #[test]
    fn reports_files_without_attributes_separately() {
        let mut u = Usage::default();
        u.add(&FileRecord {
            private: None,
            ..file(1, 100)
        });
        assert_eq!(u.reclaimable(), reclaimable(0, 0, 100));
    }

    #[test]
    fn leaves_a_group_incomplete_when_one_copy_has_no_attributes() {
        let unknown = FileRecord {
            private: None,
            ..clone_of(7, 2, 2, 100, 0)
        };
        let usage = usage_of(&[clone_of(7, 2, 1, 100, 0), unknown]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 100));
    }

    #[test]
    fn ignores_an_unmeasured_hard_link_with_a_name_outside() {
        let unknown = FileRecord {
            private: None,
            ..linked(1, 2, 100)
        };
        assert_eq!(usage_of(&[unknown]).reclaimable(), reclaimable(0, 0, 0));
    }

    // Records that disagree with each other, as a file system that changes during a scan gives.
    fn disagreeing_records() -> [FileRecord; 9] {
        let shared_name = FileRecord {
            links: 2,
            ..clone_of(7, 3, 3, 90, 5)
        };
        let unknown_name = FileRecord {
            private: None,
            ..linked(4, 2, 30)
        };
        [
            clone_of(7, 3, 1, 100, 0),
            clone_of(7, 2, 2, 80, 0),
            shared_name,
            FileRecord {
                allocated: mb(70),
                private: Some(mb(2)),
                clone: None,
                ..shared_name
            },
            unknown_name,
            linked(4, 2, 40),
            file(5, 10),
            // A complete group whose members differ in size.
            clone_of(8, 2, 8, 100, 10),
            clone_of(8, 2, 9, 60, 5),
        ]
    }

    // Rotations of the records and of their reverse, each split in two and merged.
    fn every_order_and_split(records: &[FileRecord]) -> Vec<Usage> {
        let mut records = records.to_vec();
        let mut usages = Vec::new();
        for turn in 0..2 * records.len() {
            records.rotate_left(1);
            if turn == records.len() {
                records.reverse();
            }
            for split in 0..=records.len() {
                let (head, tail) = records.split_at(split);
                let mut usage = usage_of(tail);
                usage.merge(&usage_of(head));
                usages.push(usage);
            }
        }
        usages
    }

    fn assert_in_every_order(records: &[FileRecord], expected: Reclaimable) {
        for usage in every_order_and_split(records) {
            assert_eq!(usage.reclaimable(), expected);
        }
    }

    #[test]
    fn gives_the_same_result_in_any_order_and_any_split() {
        for usage in every_order_and_split(&disagreeing_records()) {
            assert_eq!(usage.reclaimable(), reclaimable(27, 72, 30));
            assert_eq!(usage.allocated(), mb(450));
        }
    }

    #[test]
    fn counts_the_smallest_size_of_a_clone_group() {
        let usage = usage_of(&[clone_of(7, 2, 1, 100, 0), clone_of(7, 2, 2, 80, 0)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 80, 0));
    }

    // Two counted members of group 7, which look complete on their own.
    fn pair_of_group_seven() -> [FileRecord; 2] {
        [clone_of(7, 2, 2, 100, 0), clone_of(7, 2, 3, 100, 0)]
    }

    #[test]
    fn leaves_out_a_group_with_a_hard_linked_member_that_stays() {
        let [b, c] = pair_of_group_seven();
        for copies in [3, 2] {
            let a = FileRecord {
                links: 2,
                ..clone_of(7, copies, 1, 100, 0)
            };
            assert_in_every_order(&[a, b, c], reclaimable(0, 0, 0));
        }
    }

    #[test]
    fn leaves_out_a_group_with_a_member_without_attributes() {
        let [b, c] = pair_of_group_seven();
        for copies in [3, 2] {
            let a = FileRecord {
                private: None,
                ..clone_of(7, copies, 1, 100, 0)
            };
            assert_in_every_order(&[a, b, c], reclaimable(0, 0, 100));
        }
    }

    #[test]
    fn leaves_out_every_group_that_the_names_of_a_file_disagree_on() {
        let [b, c] = pair_of_group_seven();
        let (d, e) = (clone_of(9, 2, 4, 100, 0), clone_of(9, 2, 5, 100, 0));
        // With three links the file stays, with two it goes; neither group is certain.
        for links in [3, 2] {
            let in_seven = FileRecord {
                links,
                ..clone_of(7, 2, 1, 100, 0)
            };
            let in_nine = FileRecord {
                links,
                ..clone_of(9, 2, 1, 100, 0)
            };
            for other in [in_nine, linked(1, links, 100)] {
                assert_in_every_order(&[in_seven, other, b, c], reclaimable(0, 0, 0));
            }
            assert_in_every_order(&[in_seven, in_nine, b, c, d, e], reclaimable(0, 0, 0));
        }
    }

    #[test]
    fn believes_the_larger_link_count() {
        let usage = usage_of(&[linked(1, 2, 100), linked(1, 3, 100)]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 0));
    }

    #[test]
    fn ignores_a_file_with_more_names_than_links() {
        let usage = usage_of(&[linked(1, 2, 100); 3]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 0));
    }

    #[test]
    fn ignores_a_group_with_more_files_than_copies() {
        let [b, c] = pair_of_group_seven();
        let usage = usage_of(&[clone_of(7, 2, 1, 100, 0), b, c]);
        assert_eq!(usage.reclaimable(), reclaimable(0, 0, 0));
    }

    #[test]
    fn believes_the_smaller_private_size_of_a_hard_link() {
        let name = |private| FileRecord {
            private: Some(mb(private)),
            ..linked(1, 2, 100)
        };
        let usage = usage_of(&[name(10), name(30)]);
        assert_eq!(usage.reclaimable(), reclaimable(10, 10, 0));
    }

    #[test]
    fn does_not_overflow_on_wrong_sizes() {
        let huge = FileRecord {
            allocated: Bytes(u64::MAX),
            private: Some(Bytes(u64::MAX)),
            ..file(1, 0)
        };
        let usage = usage_of(&[huge, huge]);
        assert_eq!(usage.reclaimable().likely, Bytes(u64::MAX));
        assert_eq!(usage.allocated(), Bytes(u64::MAX));
    }

    fn overstated(links: u32) -> FileRecord {
        FileRecord {
            private: Some(mb(150)),
            ..linked(1, links, 100)
        }
    }

    #[test]
    fn never_counts_more_private_bytes_than_a_file_holds() {
        let usage = usage_of(&[overstated(1)]);
        assert_eq!(usage.reclaimable(), reclaimable(100, 100, 0));
    }

    #[test]
    fn never_counts_more_private_bytes_than_a_hard_linked_file_holds() {
        let usage = usage_of(&[overstated(2), overstated(2)]);
        assert_eq!(usage.reclaimable(), reclaimable(100, 100, 0));
    }

    #[test]
    fn du_total_counts_every_clone_but_each_hard_link_once() {
        let usage = usage_of(&[
            clone_of(7, 2, 1, 100, 0),
            clone_of(7, 2, 2, 100, 0),
            linked(3, 2, 50),
            linked(3, 2, 50),
        ]);
        assert_eq!(usage.allocated(), mb(250));
        assert_eq!(usage_of(&[linked(3, 2, 50)]).allocated(), mb(50));
    }

    #[test]
    fn formats_like_finder() {
        assert_eq!(Bytes(999).to_string(), "999 B");
        assert_eq!(Bytes(572_000_000).to_string(), "572 MB");
        assert_eq!(Bytes(1_640_000_000).to_string(), "1.6 GB");
    }

    #[test]
    fn never_rounds_a_size_up() {
        let sizes = [
            (1_999, "1 KB"),
            (999_999, "999 KB"),
            (1_503_232, "1 MB"),
            (999_999_999, "999 MB"),
            (1_699_999_999, "1.6 GB"),
            (999_999_999_999, "999.9 GB"),
            (1_099_999_999_999, "1.0 TB"),
            (u64::MAX, "18446744.0 TB"),
        ];
        for (size, shown) in sizes {
            assert_eq!(Bytes(size).to_string(), shown, "{size}");
        }
    }

    #[test]
    fn starts_a_unit_at_exactly_one() {
        assert_eq!(Bytes(1_000).to_string(), "1 KB");
        assert_eq!(Bytes(1_000_000).to_string(), "1 MB");
        assert_eq!(Bytes(1_000_000_000).to_string(), "1.0 GB");
        assert_eq!(Bytes(1_000_000_000_000).to_string(), "1.0 TB");
    }
}
