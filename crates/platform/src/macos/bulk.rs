//! Reads all entries of a folder, and what is known about each, in few system calls.
//!
//! The only file with `unsafe` for scanning. The layout of the records is that of
//! `man 2 getattrlist` and `man 2 getattrlistbulk`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Seek};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desilt_core::ports::PortError;
use desilt_core::usage::{Bytes, CloneInfo, FileRecord};

use super::port_error;

// What `libc` lacks, from `<sys/attr.h>`; see `man 2 getattrlist`.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const ATTR_CMNEXT_EXT_FLAGS: u32 = 0x0000_0200;
const ATTR_CMNEXT_CLONE_REFCNT: u32 = 0x0000_1000;
/// EF_MAY_SHARE_BLOCKS and EF_SHARES_ALL_BLOCKS of `<sys/stat.h>`.
const MAY_SHARE_BLOCKS: u64 = 0x01 | 0x40;
// `enum vtype` of `<sys/vnode.h>`.
const REGULAR_TYPE: u32 = 1; // VREG
const FOLDER_TYPE: u32 = 2; // VDIR
/// VBLK, VCHR, VLNK, VSOCK and VFIFO: devices, symlinks, sockets and pipes.
const TYPES_WITHOUT_DATA: std::ops::RangeInclusive<u32> = 3..=7;

const FIRST_BUFFER: usize = 256 * 1024;
/// No record comes near this, so a system that still asks for more is not believed.
const LARGEST_BUFFER: usize = 64 * 1024 * 1024;

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub kind: EntryKind,
    /// Zero when the system did not say. For a mount point it is the device below it.
    pub device: u64,
    /// `None` for a folder, or when the system did not say enough about the entry.
    pub record: Option<FileRecord>,
    /// When what it holds was last changed, of a link itself and not of what it leads to.
    /// `None` when the system did not say.
    pub modified: Option<SystemTime>,
    /// Its private size was not asked for, and may be less than what it has allocated.
    pub needs_private_size: bool,
}

/// What a listing asks each file about data that it shares with others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// How much is its own. In a folder of many small files this takes longer than all the rest.
    PrivateSize,
    /// Whether it may share any. One that shares none is taken to have all of its own, which is
    /// true on a volume without snapshots. The private size says the same once the data is on
    /// the disk, and may be zero before. A file with a resource fork is never taken to have all
    /// of its own: macOS does not say when only the fork is shared.
    WhetherShared,
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    /// A regular file.
    File,
    /// A symlink, a socket and anything else that is neither, and holds no entries.
    Other,
    /// What it is, or how much a file holds, could not be read.
    Unreadable,
}

/// Replaces `entries` with all entries of `folder`, which must not have been read from yet.
/// `buffer` is scratch space, reused between calls, that grows as needed.
pub fn read_folder(
    folder: &File,
    ask: Ask,
    buffer: &mut Vec<u8>,
    entries: &mut Vec<Entry>,
) -> Result<(), PortError> {
    if buffer.is_empty() {
        buffer.resize(FIRST_BUFFER, 0);
    }
    entries.clear();
    loop {
        match read_some(folder, ask, buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => parse(buffer, count, entries)?,
            Err(error) if error.raw_os_error() == Some(libc::ERANGE) => {
                grow(buffer)?;
                // Going on from here could give a name twice, so all of it is read again.
                start_over(folder, entries)?;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                start_over(folder, entries)?;
            }
            Err(error) => return Err(port_error(error)),
        }
    }
}

fn grow(buffer: &mut Vec<u8>) -> Result<(), PortError> {
    let larger = buffer.len().saturating_mul(2);
    if larger > LARGEST_BUFFER {
        return Err(broken("asks for an endless buffer"));
    }
    buffer.resize(larger, 0);
    Ok(())
}

fn start_over(mut folder: &File, entries: &mut Vec<Entry>) -> Result<(), PortError> {
    entries.clear();
    folder.rewind().map_err(port_error)
}

/// Fills `buffer` with the next records and returns how many there are, zero at the end.
fn read_some(folder: &File, ask: Ask, buffer: &mut [u8]) -> io::Result<usize> {
    let (about_fork, about_sharing) = match ask {
        Ask::PrivateSize => (0, libc::ATTR_CMNEXT_PRIVATESIZE),
        Ask::WhetherShared => (libc::ATTR_FILE_RSRCALLOCSIZE, ATTR_CMNEXT_EXT_FLAGS),
    };
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_DEVID
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FLAGS
            | libc::ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: 0,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE | about_fork,
        forkattr: about_sharing | libc::ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_CLONE_REFCNT,
    };
    // SAFETY: the descriptor is open while `folder` is borrowed, `wanted` is a whole
    // `attrlist` that outlives the call, and the system writes no more than the length of
    // `buffer`, which is the one passed.
    let count = unsafe {
        libc::getattrlistbulk(
            folder.as_raw_fd(),
            (&raw mut wanted).cast(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            u64::from(libc::FSOPT_ATTR_CMN_EXTENDED),
        )
    };
    // Only -1 does not fit, and it means that `errno` says why.
    usize::try_from(count).map_err(|_| io::Error::last_os_error())
}

fn broken(what: &str) -> PortError {
    PortError::Other(format!("the system {what} while listing a folder"))
}

/// Takes `count` records from the start of `bytes`.
fn parse(bytes: &[u8], count: usize, entries: &mut Vec<Entry>) -> Result<(), PortError> {
    let mut rest = bytes;
    for _ in 0..count {
        let length = Fields::new(rest).u32()? as usize;
        let split = rest.split_at_checked(length);
        let (record, after) = split.ok_or_else(|| broken("cut a record short"))?;
        entries.push(parse_record(record)?);
        rest = after;
    }
    Ok(())
}

/// The attributes that the system says one record holds.
struct Returned {
    common: u32,
    file: u32,
    extended: u32,
}

/// The fields of one record, read in the order they are packed, without padding.
struct Fields<'a> {
    record: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    fn new(record: &'a [u8]) -> Self {
        Fields { record, at: 0 }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], PortError> {
        let rest = self.record.get(self.at..);
        let taken = rest.and_then(|rest| rest.first_chunk::<N>());
        self.at = self.at.saturating_add(N);
        taken.copied().ok_or_else(|| broken("left out a field"))
    }

    fn u32(&mut self) -> Result<u32, PortError> {
        self.take().map(u32::from_ne_bytes)
    }

    fn i32(&mut self) -> Result<i32, PortError> {
        self.take().map(i32::from_ne_bytes)
    }

    fn u64(&mut self) -> Result<u64, PortError> {
        self.take().map(u64::from_ne_bytes)
    }

    /// A size. A negative one cannot be true, and counts as not said.
    fn size(&mut self) -> Result<Option<Bytes>, PortError> {
        let size = self.take().map(i64::from_ne_bytes)?;
        Ok(u64::try_from(size).ok().map(Bytes))
    }

    /// A `timespec`, as `man 2 getattrlist` packs it: the seconds, then the nanoseconds.
    fn time(&mut self) -> Result<Option<SystemTime>, PortError> {
        let seconds = self.take().map(i64::from_ne_bytes)?;
        let nanoseconds = self.take().map(i64::from_ne_bytes)?;
        Ok(system_time(seconds, nanoseconds))
    }

    /// Reads the next field with `read`, if the returned set has `bit`.
    fn optional<T>(
        &mut self,
        set: u32,
        bit: u32,
        read: impl FnOnce(&mut Self) -> Result<T, PortError>,
    ) -> Result<Option<T>, PortError> {
        (set & bit != 0).then(|| read(self)).transpose()
    }

    fn returned(&mut self) -> Result<Returned, PortError> {
        let [common, _volume, _folder, file, extended] = [
            self.u32()?,
            self.u32()?,
            self.u32()?,
            self.u32()?,
            self.u32()?,
        ];
        Ok(Returned {
            common,
            file,
            extended,
        })
    }

    /// The name lies elsewhere in the record, at an offset from the reference to it.
    fn name(&mut self) -> Result<OsString, PortError> {
        let reference = self.at;
        let (offset, length) = (self.i32()?, self.u32()?);
        let start = reference.checked_add_signed(offset as isize);
        let end = start.and_then(|start| start.checked_add(length as usize));
        let bytes = start
            .zip(end)
            .and_then(|(start, end)| self.record.get(start..end));
        match bytes {
            Some([name @ .., 0]) if is_one_name(name) => Ok(OsString::from_vec(name.to_vec())),
            _ => Err(broken("gave a broken name")),
        }
    }
}

/// The time so long after 1970, or before it for negative `seconds`. The nanoseconds go
/// forward from the second either way, and ones that no second holds count as not said.
fn system_time(seconds: i64, nanoseconds: i64) -> Option<SystemTime> {
    let nanoseconds = u32::try_from(nanoseconds).ok()?;
    let fraction = (nanoseconds < 1_000_000_000).then(|| Duration::new(0, nanoseconds))?;
    let whole = Duration::from_secs(seconds.unsigned_abs());
    let second = if seconds < 0 {
        UNIX_EPOCH.checked_sub(whole)
    } else {
        UNIX_EPOCH.checked_add(whole)
    };
    second?.checked_add(fraction)
}

/// Whether joining `name` to a folder gives a path directly inside it.
fn is_one_name(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn parse_record(record: &[u8]) -> Result<Entry, PortError> {
    let mut fields = Fields::new(record);
    fields.u32()?; // The length, which the caller has used.
    let returned = fields.returned()?;
    let common = returned.common;
    let error = fields.optional(common, ATTR_CMN_ERROR, Fields::u32)?;
    let name = fields.optional(common, libc::ATTR_CMN_NAME, Fields::name)?;
    if error.is_some_and(|error| error != 0) {
        // What follows may not be there, and an entry may not even have a name.
        return Ok(Entry {
            name: name.unwrap_or_default(),
            kind: EntryKind::Unreadable,
            device: 0,
            record: None,
            modified: None,
            needs_private_size: false,
        });
    }
    let name = name.ok_or_else(|| broken("gave no name"))?;
    let device = fields.optional(common, libc::ATTR_CMN_DEVID, Fields::i32)?;
    let vtype = fields.optional(common, libc::ATTR_CMN_OBJTYPE, Fields::u32)?;
    let modified = fields.optional(common, libc::ATTR_CMN_MODTIME, Fields::time)?;
    let (kind, contents) = read_contents(&mut fields, &returned, vtype)?;
    Ok(Entry {
        name,
        kind,
        // As `std` widens `st_dev`.
        device: device.map_or(0, |device| device as u64),
        record: contents.map(|(record, _)| record),
        modified: modified.flatten(),
        needs_private_size: contents.is_some_and(|(_, needs_private_size)| needs_private_size),
    })
}

/// What is known about a file, and whether its private size is yet to be asked for.
type Contents = (FileRecord, bool);

/// What the entry is, going by its type, and its record if it has one.
fn read_contents(
    fields: &mut Fields<'_>,
    returned: &Returned,
    vtype: Option<u32>,
) -> Result<(EntryKind, Option<Contents>), PortError> {
    match vtype {
        Some(FOLDER_TYPE) => Ok((EntryKind::Folder, None)),
        Some(REGULAR_TYPE) => Ok(match file_record(fields, returned)? {
            // It holds something, and nothing says how much.
            None => (EntryKind::Unreadable, None),
            record => (EntryKind::File, record),
        }),
        Some(other) if TYPES_WITHOUT_DATA.contains(&other) => {
            Ok((EntryKind::Other, file_record(fields, returned)?))
        }
        // No type, or one that does not say whether it is a folder with anything in it.
        Some(_) | None => Ok((EntryKind::Unreadable, None)),
    }
}

/// `None` when the system did not say which inode it is, how many names it has or its size.
fn file_record(
    fields: &mut Fields<'_>,
    returned: &Returned,
) -> Result<Option<Contents>, PortError> {
    let (file, extended) = (returned.file, returned.extended);
    let flags = fields.optional(returned.common, libc::ATTR_CMN_FLAGS, Fields::u32)?;
    let is_compressed = flags.is_some_and(|flags| flags & libc::UF_COMPRESSED != 0);
    let inode = fields.optional(returned.common, libc::ATTR_CMN_FILEID, Fields::u64)?;
    let links = fields.optional(file, libc::ATTR_FILE_LINKCOUNT, Fields::u32)?;
    let allocated = fields.optional(file, libc::ATTR_FILE_ALLOCSIZE, Fields::size)?;
    let fork = fields.optional(file, libc::ATTR_FILE_RSRCALLOCSIZE, Fields::size)?;
    let private = fields.optional(extended, libc::ATTR_CMNEXT_PRIVATESIZE, Fields::size)?;
    let id = fields.optional(extended, libc::ATTR_CMNEXT_CLONEID, Fields::u64)?;
    let sharing = fields.optional(extended, ATTR_CMNEXT_EXT_FLAGS, Fields::u64)?;
    let copies = fields.optional(extended, ATTR_CMNEXT_CLONE_REFCNT, Fields::u32)?;
    // Every file on APFS has a clone id; only one that is shared matters.
    let clone = id
        .zip(copies)
        .filter(|&(_, copies)| copies > 1)
        .map(|(id, copies)| CloneInfo { id, copies });
    let shares_nothing = sharing.is_some_and(|flags| flags & MAY_SHARE_BLOCKS == 0)
        && fork.flatten() == Some(Bytes(0));
    let private = match private {
        Some(private) => private,
        None => allocated.flatten().filter(|_| shares_nothing),
    };
    let known = inode.zip(links).zip(allocated.flatten());
    let record = known.map(|((inode, links), allocated)| FileRecord {
        inode,
        links,
        allocated,
        // The system reports 0 for a compressed file, though removing it frees space.
        private: private.filter(|_| !is_compressed),
        clone,
    });
    let was_asked = extended & libc::ATTR_CMNEXT_PRIVATESIZE != 0;
    let needs_private_size = !was_asked && !shares_nothing && !is_compressed;
    Ok(record.map(|record| (record, needs_private_size)))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::ffi::CString;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileExt, MetadataExt, symlink};
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    use desilt_core::usage::{Bytes, CloneInfo};
    use tempfile::TempDir;

    use super::*;

    fn read_with(folder: &Path, buffer: &mut Vec<u8>) -> Vec<Entry> {
        let folder = File::open(folder).unwrap();
        // Left over from the folder before, and to be dropped.
        let mut entries = vec![unreadable("stale")];
        read_folder(&folder, Ask::PrivateSize, buffer, &mut entries).unwrap();
        entries
    }

    /// Sorted by name.
    fn read_asking(folder: &Path, ask: Ask) -> Vec<Entry> {
        let mut entries = Vec::new();
        let folder = File::open(folder).unwrap();
        read_folder(&folder, ask, &mut Vec::new(), &mut entries).unwrap();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    fn read(folder: &Path) -> Vec<Entry> {
        read_with(folder, &mut Vec::new())
    }

    fn unreadable(name: &str) -> Entry {
        Entry {
            name: name.into(),
            kind: EntryKind::Unreadable,
            device: 0,
            record: None,
            modified: None,
            needs_private_size: false,
        }
    }

    fn names(entries: &[Entry]) -> HashSet<OsString> {
        let names: HashSet<_> = entries.iter().map(|e| e.name.clone()).collect();
        assert_eq!(names.len(), entries.len(), "a name twice");
        names
    }

    #[test]
    fn inode_links_and_size_match_metadata() {
        let temp = TempDir::new().unwrap();
        for n in 0..50 {
            let file = temp.path().join(format!("f{n}"));
            fs::write(&file, vec![1; n * 997]).unwrap();
        }
        fs::hard_link(temp.path().join("f7"), temp.path().join("second")).unwrap();
        fs::create_dir(temp.path().join("folder")).unwrap();

        let entries = read(temp.path());

        assert_eq!(names(&entries).len(), 52);
        for entry in entries {
            let real = fs::symlink_metadata(temp.path().join(&entry.name)).unwrap();
            assert_eq!(entry.device, real.dev());
            if real.is_dir() {
                assert_eq!((entry.kind, entry.record), (EntryKind::Folder, None));
                continue;
            }
            let record = entry.record.unwrap();
            assert_eq!(entry.kind, EntryKind::File);
            assert_eq!(record.inode, real.ino());
            assert_eq!(u64::from(record.links), real.nlink());
            assert_eq!(record.allocated, Bytes(real.blocks() * 512));
            assert!(record.private.is_some());
            // Every file has a clone id, so only a shared one is kept.
            assert_eq!(record.clone, None);
        }
    }

    #[test]
    fn the_time_of_what_is_not_a_folder_matches_metadata() {
        let temp = TempDir::new().unwrap();
        fs::write(temp.path().join("file"), "x").unwrap();
        symlink("file", temp.path().join("link")).unwrap();
        // Before 1970, with a fraction of a second.
        let old = UNIX_EPOCH - Duration::new(1000, 250);
        let file = File::options().write(true).open(temp.path().join("file"));
        file.unwrap().set_modified(old).unwrap();

        for entry in read(temp.path()) {
            let real = fs::symlink_metadata(temp.path().join(&entry.name)).unwrap();
            assert_eq!(entry.modified, real.modified().ok(), "{:?}", entry.name);
        }
    }

    #[test]
    fn reads_a_folder_with_5000_files() {
        let temp = TempDir::new().unwrap();
        for n in 0..5000 {
            File::create(temp.path().join(format!("file-{n}"))).unwrap();
        }

        assert_eq!(names(&read(temp.path())).len(), 5000);
    }

    #[test]
    fn grows_a_small_buffer_without_repeating_a_name() {
        let temp = TempDir::new().unwrap();
        for n in 0..40 {
            File::create(temp.path().join(format!("short-{n}"))).unwrap();
        }
        // Only the longer records overflow a buffer that holds the short ones, so the
        // folder has been partly read when the buffer grows.
        for n in 0..5 {
            File::create(temp.path().join(format!("{n}{}", "x".repeat(250)))).unwrap();
        }

        for size in [1, 32, 100, 200, 300] {
            let mut buffer = vec![0; size];
            assert_eq!(names(&read_with(temp.path(), &mut buffer)).len(), 45);
            assert!(buffer.len() > size);
        }
    }

    #[test]
    fn keeps_long_and_non_ascii_names() {
        let temp = TempDir::new().unwrap();
        let expected: HashSet<OsString> = [
            "a".repeat(255),
            // 85 characters of 3 bytes each, the most that fits.
            "ữ".repeat(85),
            "Hu\u{31b}o\u{31b}ng".to_owned(),
            "Bùi 📦".to_owned(),
        ]
        .map(OsString::from)
        .into();
        for name in &expected {
            File::create(temp.path().join(name)).unwrap();
        }

        assert_eq!(names(&read(temp.path())), expected);
    }

    #[test]
    fn reads_an_empty_folder() {
        let temp = TempDir::new().unwrap();

        assert_eq!(read(temp.path()), []);
    }

    #[test]
    fn reports_a_clone_only_when_the_group_has_more_copies() {
        let temp = TempDir::new().unwrap();
        fs::write(temp.path().join("a"), vec![7; 1 << 20]).unwrap();
        // On APFS `fs::copy` makes a clone.
        fs::copy(temp.path().join("a"), temp.path().join("b")).unwrap();

        let entries = read(temp.path());

        let clones: Vec<CloneInfo> = entries
            .iter()
            .filter_map(|e| e.record.unwrap().clone)
            .collect();
        assert_eq!(clones.len(), 2);
        assert_eq!(clones[0], clones[1]);
        assert_eq!(clones[0].copies, 2);
    }

    // It is what lets a scan leave out the slow question.
    #[test]
    fn a_file_that_shares_nothing_has_all_that_it_has_allocated() {
        let temp = TempDir::new().unwrap();
        let file = |name: &str| temp.path().join(name);
        fs::write(file("empty"), "").unwrap();
        fs::write(file("small"), "x").unwrap();
        fs::write(file("large"), vec![1; 3 << 20]).unwrap();
        fs::hard_link(file("large"), file("linked")).unwrap();
        symlink("large", file("symlink")).unwrap();
        let hole = File::create(file("hole")).unwrap();
        hole.set_len(5 << 20).unwrap();
        hole.write_all_at(&[1; 9000], 2 << 20).unwrap();
        for original in ["cloned", "edited"] {
            fs::write(file(original), vec![1; 1 << 20]).unwrap();
            fs::copy(file(original), file(&format!("{original}-copy"))).unwrap();
        }
        let edited = File::options().write(true).open(file("edited")).unwrap();
        edited.write_all_at(&[2; 5000], 0).unwrap();
        fs::create_dir(file("folder")).unwrap();
        fs::write(file("folder/inside"), "x").unwrap();
        clone_folder(&file("folder"), &file("folder-copy"));
        wait_for_the_disk(temp.path());

        let asked = read_asking(temp.path(), Ask::PrivateSize);
        let told = read_asking(temp.path(), Ask::WhetherShared);

        let mut shared = Vec::new();
        for (asked, told) in asked.into_iter().zip(told) {
            assert!(!asked.needs_private_size);
            if told.needs_private_size {
                assert_eq!(told.record.unwrap().private, None);
                shared.push(told.name);
            } else {
                assert_eq!(told, asked);
            }
        }
        let clones = ["cloned", "cloned-copy", "edited", "edited-copy"];
        assert_eq!(shared, clones);
        for folder in ["folder", "folder-copy"] {
            let inside = read_asking(&file(folder), Ask::WhetherShared);
            assert!(inside[0].needs_private_size, "{folder}");
        }
    }

    /// Until its data is on the disk, a file may have a private size of zero.
    fn wait_for_the_disk(folder: &Path) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                File::open(entry.path()).unwrap().sync_all().unwrap();
            }
        }
    }

    /// Clones a folder in one call, as Finder does when it copies one.
    fn clone_folder(from: &Path, to: &Path) {
        let [from, to] = [from, to].map(|path| CString::new(path.as_os_str().as_bytes()).unwrap());
        // SAFETY: both paths end in a zero and outlive the call.
        let cloned = unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) };
        assert_eq!(cloned, 0, "{}", io::Error::last_os_error());
    }

    // The clones share the fork, and macOS sets no flag for it.
    #[test]
    fn a_file_with_a_resource_fork_has_to_be_asked() {
        let temp = TempDir::new().unwrap();
        let file = |name: &str| temp.path().join(name);
        for (name, data) in [("both", "x"), ("only-fork", "")] {
            fs::write(file(name), data).unwrap();
            fs::write(file(name).join("..namedfork/rsrc"), vec![1; 100_000]).unwrap();
        }
        fs::copy(file("only-fork"), file("only-fork-copy")).unwrap();

        let told = read_asking(temp.path(), Ask::WhetherShared);

        assert_eq!(told.len(), 3);
        for entry in told {
            let record = entry.record.unwrap();
            assert!(record.allocated > Bytes(100_000));
            assert_eq!((record.private, entry.needs_private_size), (None, true));
        }
    }

    // Hand-made records, for what a healthy disk does not produce.

    const RETURNED: u32 = libc::ATTR_CMN_RETURNED_ATTRS;
    const NAME: u32 = libc::ATTR_CMN_NAME;
    const ERROR: u32 = ATTR_CMN_ERROR;
    const DEVID: u32 = libc::ATTR_CMN_DEVID;
    const OBJTYPE: u32 = libc::ATTR_CMN_OBJTYPE;
    const MODTIME: u32 = libc::ATTR_CMN_MODTIME;
    const FLAGS: u32 = libc::ATTR_CMN_FLAGS;
    const FILEID: u32 = libc::ATTR_CMN_FILEID;
    const LINKS: u32 = libc::ATTR_FILE_LINKCOUNT;
    const ALLOC: u32 = libc::ATTR_FILE_ALLOCSIZE;
    const PRIVATE: u32 = libc::ATTR_CMNEXT_PRIVATESIZE;
    const CLONEID: u32 = libc::ATTR_CMNEXT_CLONEID;
    const REFCNT: u32 = ATTR_CMNEXT_CLONE_REFCNT;
    const SHARING: u32 = ATTR_CMNEXT_EXT_FLAGS;
    const FORK: u32 = libc::ATTR_FILE_RSRCALLOCSIZE;
    const ALL_COMMON: u32 = RETURNED | NAME | DEVID | OBJTYPE | FLAGS | FILEID;

    /// One record: the returned set, then `fields`, then the name it refers to.
    fn record(sets: [u32; 3], before_name: &[u32], after_name: &[u8], name: &[u8]) -> Vec<u8> {
        let [common, file, extended] = sets;
        let mut bytes = vec![0; 4];
        for set in [common, 0, 0, file, extended] {
            bytes.extend(set.to_ne_bytes());
        }
        for field in before_name {
            bytes.extend(field.to_ne_bytes());
        }
        if common & NAME != 0 {
            let offset = 8 + after_name.len() as i32;
            bytes.extend(offset.to_ne_bytes());
            bytes.extend((name.len() as u32 + 1).to_ne_bytes());
        }
        bytes.extend(after_name);
        if common & NAME != 0 {
            bytes.extend(name);
            bytes.push(0);
        }
        let length = bytes.len() as u32;
        bytes[..4].copy_from_slice(&length.to_ne_bytes());
        bytes
    }

    /// The fields of a regular file, with a clone group of two.
    fn file_fields(flags: u32, file: u32, extended: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(5_i32.to_ne_bytes());
        bytes.extend(1_u32.to_ne_bytes()); // VREG
        bytes.extend(flags.to_ne_bytes());
        bytes.extend(42_u64.to_ne_bytes());
        if file & LINKS != 0 {
            bytes.extend(1_u32.to_ne_bytes());
        }
        if file & ALLOC != 0 {
            bytes.extend(8192_i64.to_ne_bytes());
        }
        if extended & PRIVATE != 0 {
            bytes.extend(4096_i64.to_ne_bytes());
        }
        if extended & CLONEID != 0 {
            bytes.extend(9_u64.to_ne_bytes());
        }
        if extended & REFCNT != 0 {
            bytes.extend(2_u32.to_ne_bytes());
        }
        bytes
    }

    fn file_record(file: u32, extended: u32) -> Vec<u8> {
        flagged_record(0, file, extended)
    }

    fn flagged_record(flags: u32, file: u32, extended: u32) -> Vec<u8> {
        let sets = [ALL_COMMON, file, extended];
        record(sets, &[], &file_fields(flags, file, extended), b"f")
    }

    fn parsed(bytes: &[u8], count: usize) -> Result<Vec<Entry>, PortError> {
        let mut entries = Vec::new();
        parse(bytes, count, &mut entries).map(|()| entries)
    }

    fn only_record(file: u32, extended: u32) -> Option<FileRecord> {
        let entries = parsed(&file_record(file, extended), 1).unwrap();
        entries[0].record
    }

    #[test]
    fn parses_a_record_with_every_field() {
        let entries = parsed(&file_record(LINKS | ALLOC, PRIVATE | CLONEID | REFCNT), 1);

        let expected = Entry {
            name: "f".into(),
            kind: EntryKind::File,
            device: 5,
            record: Some(FileRecord {
                inode: 42,
                links: 1,
                allocated: Bytes(8192),
                private: Some(Bytes(4096)),
                clone: Some(CloneInfo { id: 9, copies: 2 }),
            }),
            modified: None,
            needs_private_size: false,
        };
        assert_eq!(entries, Ok(vec![expected]));
    }

    #[test]
    fn trusts_only_the_returned_fields() {
        let without_private = only_record(LINKS | ALLOC, CLONEID | REFCNT).unwrap();
        assert_eq!(without_private.private, None);
        assert_eq!(without_private.clone, Some(CloneInfo { id: 9, copies: 2 }));
        for extended in [PRIVATE | CLONEID, PRIVATE | REFCNT, PRIVATE] {
            assert_eq!(only_record(LINKS | ALLOC, extended).unwrap().clone, None);
        }
    }

    #[test]
    fn goes_by_the_flags_only_when_the_private_size_was_not_asked_for() {
        let read_with_fork = |flags: u32, extended: u32, sharing: u64, fork: Option<i64>| {
            let file = LINKS | ALLOC;
            let mut fields = file_fields(flags, file, 0);
            fields.extend(fork.iter().flat_map(|size| size.to_ne_bytes()));
            if extended & PRIVATE != 0 {
                fields.extend(4096_i64.to_ne_bytes());
            }
            if extended & SHARING != 0 {
                fields.extend(sharing.to_ne_bytes());
            }
            let file = file | fork.map_or(0, |_| FORK);
            let sets = [ALL_COMMON, file, extended];
            let entry = parsed(&record(sets, &[], &fields, b"f"), 1)
                .unwrap()
                .remove(0);
            (entry.record.unwrap().private, entry.needs_private_size)
        };

        let read = |flags, extended, sharing| read_with_fork(flags, extended, sharing, Some(0));

        let all_of_it = Some(Bytes(8192));
        assert_eq!(read(0, SHARING, 0), (all_of_it, false));
        // EF_NO_XATTRS, which says nothing about data.
        assert_eq!(read(0, SHARING, 0x02), (all_of_it, false));
        assert_eq!(read(0, SHARING, 0x01), (None, true));
        assert_eq!(read(0, SHARING, 0x40), (None, true));
        assert_eq!(read(0, PRIVATE | SHARING, 0), (Some(Bytes(4096)), false));
        // Neither was said.
        assert_eq!(read(0, 0, 0), (None, true));
        // A resource fork, one of a size that cannot be, and nothing said about one.
        for fork in [Some(4096), Some(-1), None] {
            assert_eq!(read_with_fork(0, SHARING, 0, fork), (None, true));
        }
        assert_eq!(read(libc::UF_COMPRESSED, SHARING, 0), (None, false));
        assert_eq!(read(libc::UF_COMPRESSED, SHARING, 0x01), (None, false));
    }

    #[test]
    fn marks_a_file_without_its_size_or_links_as_unreadable() {
        for file in [LINKS, ALLOC, 0] {
            let entries = parsed(&file_record(file, PRIVATE), 1).unwrap();

            assert_eq!(entries[0].kind, EntryKind::Unreadable, "{file}");
            assert_eq!(entries[0].record, None);
        }
    }

    #[test]
    fn does_not_know_the_private_size_of_a_compressed_file() {
        let bytes = flagged_record(libc::UF_COMPRESSED, LINKS | ALLOC, PRIVATE);

        let record = parsed(&bytes, 1).unwrap()[0].record.unwrap();

        assert_eq!(record.private, None);
        assert_eq!(record.allocated, Bytes(8192));
    }

    /// An entry that says its type and nothing else.
    fn of_type(vtype: u32) -> Entry {
        let bytes = record(
            [RETURNED | NAME | OBJTYPE, 0, 0],
            &[],
            &vtype.to_ne_bytes(),
            b"f",
        );
        // The name comes first, so the type lies between its reference and its bytes.
        parsed(&bytes, 1).unwrap().remove(0)
    }

    #[test]
    fn knows_which_types_of_entry_hold_no_data() {
        // VBLK, VCHR, VLNK, VSOCK and VFIFO of `enum vtype`.
        for vtype in 3..=7 {
            let entry = of_type(vtype);
            assert_eq!(
                (entry.kind, entry.record),
                (EntryKind::Other, None),
                "{vtype}"
            );
        }
        // VNON, VBAD, VSTR, VCPLX and whatever may come.
        for vtype in [0, 8, 9, 10, 99] {
            assert_eq!(of_type(vtype).kind, EntryKind::Unreadable, "{vtype}");
        }
    }

    /// The time of an entry that says its type, its time and its flags.
    fn time_of(seconds: i64, nanoseconds: i64) -> Option<SystemTime> {
        let mut fields = 1_u32.to_ne_bytes().to_vec(); // VREG
        fields.extend(seconds.to_ne_bytes());
        fields.extend(nanoseconds.to_ne_bytes());
        fields.extend(0_u32.to_ne_bytes()); // flags
        let sets = [RETURNED | NAME | OBJTYPE | MODTIME | FLAGS, 0, 0];
        let bytes = record(sets, &[], &fields, b"f");
        parsed(&bytes, 1).unwrap()[0].modified
    }

    #[test]
    fn reads_a_time_before_or_after_1970() {
        let second = Duration::from_secs(1);

        assert_eq!(time_of(0, 0), Some(UNIX_EPOCH));
        assert_eq!(
            time_of(1, 999_999_999),
            Some(UNIX_EPOCH + second * 2 - Duration::new(0, 1))
        );
        // The nanoseconds go forward from the second, also below zero.
        assert_eq!(
            time_of(-2, 5),
            Some(UNIX_EPOCH - second * 2 + Duration::new(0, 5))
        );
    }

    #[test]
    fn a_time_with_impossible_nanoseconds_is_not_said() {
        for nanoseconds in [-1, 1_000_000_000, i64::MIN, i64::MAX] {
            assert_eq!(time_of(7, nanoseconds), None, "{nanoseconds}");
        }
    }

    #[test]
    fn rejects_a_time_cut_short() {
        let sets = [RETURNED | NAME | OBJTYPE | MODTIME, 0, 0];
        let mut fields = 1_u32.to_ne_bytes().to_vec();
        fields.extend(7_i64.to_ne_bytes());

        // Nothing but the name follows, which is too short to stand in for the nanoseconds.
        assert_broken(&record(sets, &[], &fields, b"f"), 1);
    }

    #[test]
    fn marks_an_entry_with_an_error_as_unreadable() {
        let named = record([RETURNED | ERROR | NAME, 0, 0], &[13], &[], b"f");
        let nameless = record([RETURNED | ERROR, 0, 0], &[13], &[], b"");
        let bytes = [named, nameless].concat();

        assert_eq!(parsed(&bytes, 2), Ok(vec![unreadable("f"), unreadable("")]));
    }

    #[test]
    fn marks_an_entry_of_unknown_type_as_unreadable() {
        let bytes = record([RETURNED | NAME, 0, 0], &[], &[], b"f");

        assert_eq!(parsed(&bytes, 1), Ok(vec![unreadable("f")]));
    }

    fn assert_broken(bytes: &[u8], count: usize) {
        let result = parsed(bytes, count);
        assert!(result.is_err(), "{bytes:?} gave {result:?}");
    }

    fn with_u32(mut bytes: Vec<u8>, at: usize, value: u32) -> Vec<u8> {
        bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
        bytes
    }

    #[test]
    fn rejects_a_broken_record() {
        let good = file_record(LINKS | ALLOC, PRIVATE);
        let length = good.len() as u32;
        for wrong in [0, 3, 23, 40, length + 1, u32::MAX] {
            assert_broken(&with_u32(good.clone(), 0, wrong), 1);
        }
        assert_broken(&good[..good.len() - 1], 1);
        // A second record that is not there.
        assert_broken(&good, 2);
        // The name starts at byte 24: its offset, then its length.
        for offset in [-100_i32, 1000, i32::MAX, i32::MIN] {
            assert_broken(&with_u32(good.clone(), 24, offset as u32), 1);
        }
        for name_length in [0, 1, 1000, u32::MAX] {
            assert_broken(&with_u32(good.clone(), 28, name_length), 1);
        }
    }

    #[test]
    fn rejects_a_name_that_is_not_one_name() {
        for name in [&b""[..], b".", b"..", b"a/b", b"a\0b"] {
            assert_broken(
                &record([RETURNED | ERROR | NAME, 0, 0], &[13], &[], name),
                1,
            );
        }
        assert_broken(&record([RETURNED | OBJTYPE, 0, 0], &[1], &[], b""), 1);
    }
}
