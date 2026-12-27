# desilt Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** CLI cho macOS tìm cache, báo mức dung lượng chắc chắn lấy lại được, giải thích vì sao xoá được, và xoá an toàn.

**Architecture:** Ba crate `core` (quyết định, không chạm ổ đĩa), `platform` (chạm ổ đĩa, không quyết định), `cli` (giao tiếp người dùng). `core` khai báo cổng, `platform` hiện thực. Chỉ `ClearedPath` xoá được, và chỉ `guard::clear` tạo ra nó.

**Tech Stack:** Rust 2024 (`rust-version = "1.100"`), clap 4, dialoguer 0.12, libc 0.2, serde 1, serde_json 1, thiserror 2, toml 1, objc2-foundation 0.3 (chỉ macOS, cho Trash). Dev: proptest 1, tempfile 3. Mọi thư viện đều đã qua `cargo deny`.

**Spec:** [bản thiết kế](2026-12-26-desilt-design.md), [kiến trúc](architecture.md), [luồng gọi hàm](call-flow.md), [quy ước code](code-conventions.md), [quy trình Git](git-workflow.md)

## Global Constraints

- **KHÔNG XOÁ GÌ TRÊN MÁY CỦA NGƯỜI DÙNG.** Yêu cầu trực tiếp của người dùng, 2026-12-26, đứng trên mọi bước khác trong kế hoạch này. Trên máy này:
  - Không chạy `desilt clean` với home thật, trừ khi có `--dry-run`.
  - Không chạy `uv cache clean`, `npm cache clean`, `pip3 cache purge`, `pnpm store prune` hay lệnh dọn dẹp nào khác, **kể cả khi đã trỏ sang cache tạm**: sai một biến môi trường là mất cache thật.
  - Không chạy Mole, và không chuyển gì vào Trash của người dùng.
  - Test chỉ được xoá file do chính nó vừa tạo, trong thư mục tạm hoặc ổ APFS ảo của nó.
  - Mọi lần thử xoá thật chạy trên máy dùng một lần của GitHub Actions (Task 15).
- Bản 1 chỉ có macOS. Không `sudo`, không tải gì từ mạng, không thu thập dữ liệu.
- Hàm tối đa 40 dòng, 4 tham số, 2 cấp lồng. `struct` tối đa 8 trường. File tối đa 400 dòng code.
- Không `unwrap`, `expect`, `panic!` ngoài test. `unsafe` chỉ có trong `crates/platform/src/macos/`.
- `std::fs::remove_*` và `rename` chỉ trong `platform/remover.rs`. `Command::new` chỉ trong `platform/tools.rs`. Test cần dùng chúng thì ghi `#[expect(clippy::disallowed_methods, reason = "...")]` ngay tại hàm trợ giúp đó, và chỉ xoá file do chính test tạo.
- `scan` và `--dry-run` không được làm thay đổi ổ đĩa, **kể cả gián tiếp qua công cụ mà chúng gọi**: `npm` tự ghi log và xoá log cũ mỗi lần chạy, `pip3` tự ghi `.pyc`.
- Mọi thư viện là mã nguồn mở: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, MPL-2.0. Lấy từ crates.io.
- Code, comment, commit, chữ trên màn hình: tiếng Anh. `docs/`: tiếng Việt.
- **Test không bao giờ đọc hay ghi home thật.** Test Trash chỉ chạy trên ổ APFS ảo, vì `trash` luôn dùng Trash của người dùng hiện tại dù `HOME` đã đổi.
- Không chắc thì không xoá: mọi lỗi đọc đều dẫn tới `Hold`.
- Commit theo Conventional Commits. Trailer duy nhất được phép: `Co-Authored-By: Claude <model đã viết commit> <noreply@anthropic.com>`, ví dụ `Claude Sonnet 5.6`. Không đưa link phiên AI vào.
- Trước mỗi commit, bốn lệnh sau phải qua (gọi tắt là **bộ kiểm tra**): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses sources advisories`.
- Dung lượng hiển thị theo hệ thập phân như Finder: 1 GB = 1.000.000.000 byte.

**Nhánh:** khi chưa có GitHub, mỗi giai đoạn là một nhánh (`feat/scan`, `feat/clean`, `docs/release`), mỗi task là một commit, và nhánh được gộp vào `main` bằng `git merge --ff-only`.

## Review Focus

1. Người dùng chuyển thư mục cache sang ổ ngoài bằng symlink: mục đó hiện lý do "symlink" và không bị xoá, các mục khác vẫn chạy. → Task 6
2. Công cụ cài qua nvm hay pyenv in thêm cảnh báo khi được hỏi vị trí cache: lấy đúng đường dẫn, hoặc giữ mục đó lại, không bao giờ dùng dòng cảnh báo làm đường dẫn. → Task 7
3. `desilt scan | head`: thoát êm, không in panic "Broken pipe". → Task 9
4. `clean` chạy trong script hoặc CI, không có bàn phím và không có `--yes`: dừng với mã 2 và nói cần thêm gì, không treo. → Task 14
5. Tên người dùng có dấu hoặc khoảng trắng, hoặc home đi qua symlink: quét và chốt chặn vẫn đúng. → Task 6

## Cấu trúc file

```
Cargo.toml  clippy.toml  deny.toml  .gitignore
.github/workflows/ci.yml
scripts/check-size.sh
rules/macos/<rule-id>/{rule.toml,fixture.toml}
crates/core/build.rs                 kiểm tra và đóng gói luật lúc build
crates/core/src/usage.rs             Bytes, FileRecord, Usage, Reclaimable
crates/core/src/guard.rs             PathFacts, Policy, approve, clear
crates/core/src/rule.rs              kiểu luật, embedded(), find()
crates/core/src/rule/types.rs        kiểu của luật, OWNER_TOOLS; ba file trong rule/ dùng chung với build.rs
crates/core/src/rule/check.rs        phép kiểm tra từng giá trị, RuleError
crates/core/src/rule/file.rs         đọc TOML thành Rule
crates/core/src/ports.rs             các trait, ReadPorts, WritePorts, PortError
crates/core/src/{survey,plan,clean}.rs
crates/platform/src/lib.rs           MacPlatform: tạo policy và các cổng
crates/platform/src/{tools,remover,journal}.rs
crates/platform/src/macos/{paths,locator,bulk,meter,apps,space,prechecks}.rs
crates/platform/tests/support/mod.rs ApfsImage
crates/cli/src/{main,lib,args,render,prompt}.rs
crates/cli/src/commands/{scan,clean,explain}.rs
```

---

# Giai đoạn 1: `scan` (nhánh `feat/scan`)

### Task 1: Dựng repo

**Files:** Create: `Cargo.toml`, `clippy.toml`, `deny.toml`, `scripts/check-size.sh`, `.github/workflows/ci.yml`, `crates/{core,platform,cli}/Cargo.toml` cùng `src/lib.rs` hoặc `src/main.rs` rỗng

**Interfaces:** Produces: package `desilt-core`, `desilt-platform`, `desilt`. `desilt_core::APP_NAME: &str = "desilt"`, dùng cho mọi chỗ cần tên. `[[bin]] name` trong `crates/cli/Cargo.toml` phải trùng, và một test trong `main.rs` so nó với `env!("CARGO_BIN_NAME")`.

- [x] **Bước 1:** `git init`, commit `docs/`, tạo nhánh `feat/scan`. (Đã làm.) `.gitignore` đã có `/target`, `/.superpowers/`, `.DS_Store`.
- [x] **Bước 2:** Chép nguyên văn cấu hình lint, `clippy.toml` và `deny.toml` từ `docs/code-conventions.md`. Thêm `[profile.release]` với `lto = true`, `codegen-units = 1`, `strip = true`.
- [x] **Bước 3:** `core/src/lib.rs` có `#![forbid(unsafe_code)]`. `core` và `platform` có `#![deny(clippy::print_stdout, clippy::print_stderr)]`.
- [x] **Bước 4:** `scripts/check-size.sh` duyệt `crates/*/src/**/*.rs`, đếm dòng không trống, không bắt đầu bằng `//`, bỏ qua module test viết ngay trong file (`#[cfg(test)]` rồi `mod <tên> {` tới dấu `}` ở đầu dòng). In file vượt 400 và thoát mã 1. Thử với một file tạm 401 dòng (mã 1), xoá file đó rồi chạy lại (mã 0).
- [x] **Bước 5:** `ci.yml` chạy trên `macos-latest`, khi có pull request và khi đẩy lên `main`. Bốn job song song: fmt cùng `check-size.sh`, clippy, test, cargo-deny.
- [x] **Bước 6:** Chạy bộ kiểm tra. Commit `build: set up workspace, lints and CI`.

### Task 2: Tính dung lượng lấy lại được

**Files:** Create: `crates/core/src/usage.rs` (test ở cuối file)

**Interfaces:** Produces:

```rust
pub struct Bytes(pub u64);                       // Display: "572 MB", "1.6 GB"
pub struct CloneInfo { pub id: u64, pub copies: u32 }
pub struct FileRecord { pub inode: u64, pub links: u32, pub allocated: Bytes, pub private: Option<Bytes>, pub clone: Option<CloneInfo> }
pub struct Reclaimable { pub at_least: Bytes, pub likely: Bytes, pub unmeasured: Bytes }
#[derive(Default)] pub struct Usage { /* private */ }
impl Usage {
    pub fn add(&mut self, record: &FileRecord);
    pub fn merge(&mut self, other: &Usage);
    pub fn reclaimable(&self) -> Reclaimable;
    pub fn allocated(&self) -> Bytes;            // what `du` would print
}
```

- [x] **Bước 1: Viết test.** Hàm trợ giúp `file(inode, mb)`, `clone_of(id, copies, inode, mb, private_mb)`, `linked(inode, links, mb)`. Số liệu lấy từ bảng đo thật ở mục 1 của bản thiết kế:

| Tên test | Đầu vào | `at_least` | `likely` |
|---|---|---|---|
| `counts_a_plain_file_once` | 1 file 100 | 100 | 100 |
| `counts_a_full_clone_group_only_as_likely` | 2 clone 100, `copies` 2, riêng 0 | 0 | 100 |
| `ignores_clones_with_a_copy_outside` | 2 clone 100, `copies` 3, riêng 0 | 0 | 0 |
| `counts_only_private_bytes_of_an_edited_clone` | 1 file 100, `copies` 1, riêng 10 | 10 | 10 |
| `ignores_a_hard_link_with_a_name_outside` | 1 link 100, `links` 2 | 0 | 0 |
| `counts_a_complete_hard_link_once` | 2 link cùng inode, `links` 2 | 100 | 100 |
| `treats_a_hard_linked_clone_as_one_copy` | clone A có 2 link, clone B, `copies` 2 | 0 | 100 |

Thêm:

```rust
#[test] fn merging_two_items_completes_a_shared_group() {
    let (mut a, mut b) = (Usage::default(), Usage::default());
    a.add(&clone_of(7, 2, 1, 100, 0));
    b.add(&clone_of(7, 2, 2, 100, 0));
    assert_eq!(a.reclaimable().likely, mb(0));
    a.merge(&b);
    assert_eq!(a.reclaimable().likely, mb(100));
}
#[test] fn reports_files_without_attributes_separately() {
    let mut u = Usage::default();
    u.add(&FileRecord { private: None, ..file(1, 100) });
    assert_eq!(u.reclaimable(), Reclaimable { at_least: mb(0), likely: mb(0), unmeasured: mb(100) });
}
#[test] fn du_total_counts_every_clone_but_each_hard_link_once() // 2 clone 100 + 1 file 2 link 50 => 250
#[test] fn formats_like_finder() // 999 => "999 B", 572_000_000 => "572 MB", 1_640_000_000 => "1.6 GB"
```

- [x] **Bước 2:** `cargo test -p desilt-core usage` → lỗi biên dịch vì chưa có kiểu.
- [x] **Bước 3: Viết code.** `add` không tính ngay mà gom: file có `links > 1` vào map theo inode (đếm số tên đã thấy). `reclaimable` làm theo thứ tự:
  1. Inode chỉ được tính khi số tên đã thấy bằng `links`. Từ đây mỗi inode là một file.
  2. `at_least` là tổng `private` của các file được tính.
  3. Gom file có `copies > 1` theo `clone.id`. Nhóm có số file bằng `copies` thì `likely` cộng thêm `allocated` của **một** file trừ tổng `private` của nhóm (không để âm).
  4. `likely` bắt đầu từ `at_least`.

  Chỉ giữ map cho file có `links > 1` hoặc `copies > 1`, vì một cache thật có hơn 860.000 file và giới hạn là 150 MB RAM.
- [x] **Bước 4:** `cargo test -p desilt-core usage` → tất cả qua. Bộ kiểm tra. Commit `feat(core): compute reclaimable bytes without overstating`.

### Task 3: Chốt chặn an toàn

**Files:** Create: `crates/core/src/guard.rs`

**Interfaces:** Produces:

```rust
pub struct FileIdentity { pub device: u64, pub inode: u64 }
/// `path` is absolute and in its on-disk spelling.
pub struct PathFacts { pub path: PathBuf, pub identity: FileIdentity, pub crosses_symlink: bool, pub owned_by_user: bool }
pub struct Policy { pub home: PathBuf, pub home_device: u64, pub protected: Vec<PathBuf>, pub cache_roots: Vec<PathBuf>, pub cache_folders: Vec<PathBuf> }
pub enum Refusal { NotPlainPath, OutsideHome, Protected, NotACacheFolder, Symlink, OtherVolume, NotOwned, ContainsRepository, ChangedSinceScan }
pub struct ApprovedPath { /* private */ }        // Clone; as_path()
pub struct ClearedPath { /* private */ }         // not Clone; as_path(), identity()
pub fn approve(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal>;
pub fn clear(approved: &ApprovedPath, fresh: PathFacts, policy: &Policy) -> Result<ClearedPath, Refusal>;
```

- [x] **Bước 1: Viết test**, home là `/Users/u`:
  - `approves_a_cache_folder`: `/Users/u/Library/Caches/X` qua.
  - `refuses_home_its_parents_and_other_places`: `/`, `/Users`, `/Users/u`, `/etc`, `/Users/u2/Library/Caches` đều `OutsideHome`.
  - `refuses_a_protected_folder_its_content_and_its_parent`: `Documents`, `Documents/a`, `Library` đều `Protected`.
  - `refuses_everything_outside_known_cache_folders`: `SourceCode/app`, `Dropbox`, `.aws`, `.config/x`, `Library/Safari`, `.cargo/bin`, `.cargo/registry`, `.npm` đều `NotACacheFolder`. Chính `Library/Caches` và `.cache` cũng vậy: chỉ thứ nằm **bên trong** `cache_roots` mới qua.
  - `approves_a_known_cache_folder_and_its_content`: `.npm/_cacache` và `.cargo/registry/src/x` qua, vì mục trong `cache_folders` được tính cả chính nó.
  - `protected_wins_inside_a_cache_root`: một mục `protected` đặt trong `Library/Caches` vẫn bị từ chối.
  - `compares_protected_names_without_case`: `/Users/u/DOCUMENTS/a` là `Protected`.
  - `refuses_dot_dot_and_relative_paths`: `/Users/u/Library/Caches/../../Documents` và `Library/Caches` là `NotPlainPath`.
  - `refuses_symlink_other_volume_and_other_owner`: mỗi cờ một ca.
  - `clearing_fails_when_the_folder_was_replaced`: inode khác là `ChangedSinceScan`.
  - `clearing_fails_when_it_became_a_symlink`: `Symlink`.
  - proptest `never_approves_anything_touching_a_protected_folder`: sinh đường dẫn từ 1 đến 6 phần, lấy từ `["Library","Caches","Documents","documents",".ssh","..",".","a b","ạ"]`. Nếu `approve` trả về `Ok` thì đường dẫn nằm hẳn trong home, không có `..`, không nằm trong và không chứa mục nào của `protected`, và nằm trong một thư mục cache đã biết. Một phần đường dẫn sinh ra phải bắt đầu từ `Library/Caches` hoặc `.cache`, nếu không gần như không có đường dẫn nào được duyệt.
- [x] **Bước 2:** Chạy, thấy lỗi biên dịch. **Bước 3:** Viết code. So sánh từng thành phần bằng `eq_ignore_ascii_case`, không so chuỗi cả đường dẫn, để `Documents2` không bị coi là nằm trong `Documents`. Riêng danh sách cho phép (`cache_roots`, `cache_folders`) so khớp chính xác từng chữ: cấm thì so rộng, cho phép thì so chặt. **Bước 4:** Test qua.
- [x] **Bước 5:** Thêm hai doc-test `compile_fail` trên `ClearedPath`: tự tạo bằng struct literal, và dùng một giá trị hai lần. `cargo test -p desilt-core --doc` qua.
- [x] **Bước 6:** Bộ kiểm tra. Commit `feat(core): add the path guard`.

### Task 4: Luật, đóng gói lúc build

**Files:** Create: `crates/core/src/rule.rs`, `crates/core/src/rule/{types,check,file}.rs`, `crates/core/build.rs`, `rules/macos/edge-cache/{rule.toml,fixture.toml}`

**Interfaces:** Produces:

```rust
pub struct RuleId(pub String);
pub enum Tier { Safe, Rebuild }
pub struct OwnerCommand { pub program: String, pub args: Vec<String> }
pub enum Location { Paths(Vec<String>), Ask { command: OwnerCommand, subdir: Option<String> } }
pub enum Action { Trash, Command { command: OwnerCommand, partial: bool } }
pub enum Precheck { UvLinkModeNotSymlink }
pub enum Verified { Pending, On(String) }
pub struct Safety { pub running: Vec<String>, pub allow_git: Option<String>, pub precheck: Option<Precheck> }
pub struct RuleText { pub name: String, pub recreated_by: String, pub cost: String, pub after: Option<String> }
pub struct Evidence { pub source: String, pub verified: Verified }
pub struct Rule { pub id: RuleId, pub tier: Tier, pub location: Location, pub action: Action, pub safety: Safety, pub text: RuleText, pub evidence: Evidence }
pub struct OwnerTool { pub program: &'static str, pub ask: &'static [&'static str], pub clean: &'static [&'static str], pub precheck: Option<Precheck>, pub subdir: Option<&'static str>, pub partial: bool, pub folders: &'static [&'static str] }
pub const OWNER_TOOLS: [OwnerTool; 4];   // uv, npm, pip3, pnpm: the only commands a rule may name, arguments included
pub fn parse(folder: &str, toml: &str) -> Result<Rule, RuleError>;   // folder must equal id
pub fn embedded() -> Vec<Rule>;                                       // sorted by id
pub fn find<'r>(rules: &'r [Rule], id: &str) -> Option<&'r Rule>;
```

Định dạng file (đã thử với `toml` 1 và `serde`, `deny_unknown_fields` ở mọi bảng):

```toml
id = "edge-cache"
os = "macos"
tier = "safe"
action = "trash"
location.paths = ["{user_caches}/Microsoft Edge"]

[safety]
running = ["Microsoft Edge.app"]

[text]
name = "Microsoft Edge cache"
recreated_by = "Edge refills it as you browse"
cost = "Pages load slower the first time"

[evidence]
source = "https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemOverview/FileSystemOverview.html"
verified = "pending"
```

Dạng lệnh: `location.ask = { program = "npm", args = [...], subdir = "_cacache" }` và `action.command = { program = "npm", args = [...], partial = false }`.

`running` là tên gói `.app` hoặc tên file chạy. `verified = "pending"` là hợp lệ, nhưng luật đó chỉ hiển thị chứ không chọn để xoá được (Task 5).

- [x] **Bước 1: Viết test** cho `parse`, mỗi ca sửa một chỗ của file mẫu:
  - `reads_a_complete_rule`
  - `rejects_a_misspelled_field`: đổi `running` thành `runing`.
  - `rejects_an_empty_source_or_running_list`: nguồn phải bắt đầu bằng `https://`.
  - `rejects_a_program_that_is_not_allowed`: `rm`, ở cả `ask` và `command`.
  - `rejects_arguments_that_are_not_allowed`: `npm exec -- rm -rf x`, `uv run x`, thừa hoặc thiếu một tham số, đổi chỗ lệnh hỏi và lệnh dọn. Lệnh và tham số phải khớp đúng một dòng của `OWNER_TOOLS`, nếu không một file luật có thể chạy bất cứ thứ gì.
  - `subdir`, `partial` và `precheck` của luật dạng lệnh phải khớp với `OWNER_TOOLS`. Luật dạng `trash` không được trỏ vào thư mục cache của một công cụ (`folders`), nếu không nó sẽ dọn cache của `uv` mà bỏ qua `precheck`.
  - Luật đặt sai chỗ (`rules/macos/x.toml`, `rules/x/rule.toml`) làm build thất bại, thay vì bị bỏ qua.
  - Luật dạng lệnh phải khai báo đúng `precheck` của công cụ: `uv` thiếu `uv-link-mode-not-symlink` là lỗi, vì dọn cache khi `uv` dùng symlink sẽ làm hỏng gói đã cài. Đường dẫn chỉ gồm ký tự ASCII.
  - `rejects_a_vague_verified_text`: chỉ nhận `pending` hoặc `<ứng dụng> <phiên bản>, macOS <phiên bản>, <YYYY-MM-DD>`.
  - `rejects_wide_patterns`: `{home}/**`, `{home}/*`, `/tmp/x`, `{user_caches}`, `{user_caches}/a*`. Dấu `*` phải đứng riêng thành một cấp, có ít nhất một thư mục có tên đứng trước dưới `{user_caches}` và ít nhất hai dưới `{home}`. `{home}/Library/Caches/...` bị từ chối, phải viết `{user_caches}`.
  - `rejects_a_folder_name_that_differs_from_the_id`
  - `every_embedded_rule_parses`: `embedded()` không rỗng.
- [x] **Bước 2:** Chạy, thấy lỗi. **Bước 3:** Viết code. `rule/types.rs` chứa các kiểu và `OWNER_TOOLS`, `rule/check.rs` chứa các phép kiểm tra và `RuleError`, `rule/file.rs` chứa kiểu `serde` thô và `parse`. Ba file này chỉ dùng lẫn nhau, không dùng gì khác của crate. `rule.rs` xuất lại chúng và thêm `embedded`, `find`. `build.rs` dùng lại cả ba file qua `#[path]`, đọc `../../rules/macos/*/rule.toml`, gọi cùng phép kiểm tra, rồi ghi bảng `include_str!` vào `OUT_DIR`. Sai thì build thất bại, thông báo gồm tên file và lý do. Có `cargo::rerun-if-changed`.
- [x] **Bước 4:** Test qua. Xoá tạm dòng `source` của `edge-cache`: `cargo build` phải thất bại và nêu đúng tên file. Hoàn lại.
- [x] **Bước 5:** `fixture.toml` với `must_go` và `must_stay` như ví dụ trong quy ước code. Bộ kiểm tra. Commit `feat(core): embed validated rules at build time`.

### Task 5: Cổng và khảo sát

**Files:** Create: `crates/core/src/ports.rs`, `crates/core/src/survey.rs`, `crates/core/tests/support/mod.rs` (cổng giả), `crates/core/tests/survey.rs`

**Interfaces:** Consumes: Task 2, 3, 4. Produces:

```rust
pub enum PortError { NotFound, Denied, ToolMissing(String), TimedOut(String), Other(String) }
pub struct Measurement { pub usage: Usage, pub unreadable: u64, pub contains_git: bool }
pub trait PathInspector { fn facts(&self, path: &Path) -> Result<PathFacts, PortError>; fn children(&self, dir: &Path) -> Result<Vec<PathBuf>, PortError>; }
pub trait CacheLocator { fn locate(&self, location: &Location) -> Result<Vec<PathBuf>, PortError>; }   // empty = not on this Mac
pub trait UsageMeter { fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError>; fn size_for_display(&self, dir: &Path) -> Result<Bytes, PortError>; }
pub trait RunningApps { fn any_running(&self, names: &[String]) -> Result<bool, PortError>; }
pub trait DiskSpace { fn available(&self) -> Result<Bytes, PortError>; fn has_snapshots(&self) -> Result<bool, PortError>; }
pub trait Prechecks { fn passes(&self, precheck: Precheck) -> Result<bool, PortError>; }
pub struct ReadPorts<'a> { paths, locator, meter, apps, space, prechecks }   // each: &'a dyn Trait

pub enum Hold { AppRunning, Refused(Refusal), Unreadable(PortError), Overlaps(RuleId), ToolMissing(String), PrecheckFailed, NotVerified }
pub struct Target { pub path: ApprovedPath, pub usage: Usage, pub unreadable: u64 }
pub struct Item { pub rule: Rule, pub targets: Vec<Target>, pub hold: Option<Hold> }
pub struct Unrecognized { pub path: PathBuf, pub size: Bytes }
pub struct Survey { pub items: Vec<Item>, pub unrecognized: Vec<Unrecognized>, pub has_snapshots: bool }
pub fn survey(rules: &[Rule], policy: &Policy, read: &ReadPorts<'_>, on_item: &mut dyn FnMut(&Item)) -> Survey;
```

- [x] **Bước 1: Viết test** với cổng giả:
  - `reports_a_ready_item`: `hold` là `None`, `on_item` được gọi đúng một lần cho mỗi luật có mặt.
  - `leaves_out_a_cache_that_is_not_on_this_mac`: `locate` trả danh sách rỗng thì không có item và không gọi `on_item`.
  - `holds_but_still_measures_when_the_app_is_running`: `AppRunning`, `targets` không rỗng.
  - `holds_when_it_cannot_tell_whether_the_app_is_running`: cổng trả `Err` thì vẫn là `AppRunning`.
  - `holds_an_unverified_rule`: `Verified::Pending` là `NotVerified`.
  - `holds_a_missing_tool`, `holds_a_failed_precheck`.
  - `holds_a_folder_that_contains_a_repository`: `contains_git`, hành động `Trash`, không có `allow_git` là `Refused(ContainsRepository)`. Với hành động `Command` thì không bị giữ.
  - `holds_a_trash_folder_that_was_not_fully_read`: `unreadable` lớn hơn 0, hành động `Trash`, không có `allow_git` thì là `Unreadable(Denied)`, vì phần không đọc được có thể chứa một repo. Luật dạng lệnh và luật có `allow_git` thì chỉ hiện số thư mục không đọc được.
  - `holds_a_folder_inside_one_the_guard_refused`: so trùng với mọi đường dẫn đã đọc thông tin, kể cả đường dẫn bị chốt chặn từ chối.
  - `one_refused_rule_does_not_stop_the_others`
  - `holds_a_folder_already_listed_by_another_rule`: hai luật trỏ vào cùng thư mục, hoặc thư mục này nằm trong thư mục kia, thì **cả hai** là `Overlaps(<id luật kia>)` và không gọi `measure`, bất kể thứ tự luật. Lý do: xoá thư mục ngoài cũng xoá luôn cache bên trong, kể cả khi ứng dụng của nó đang chạy. Thư mục `a/bc` không bị coi là nằm trong `a/b`.
  - `an_owner_tool_and_a_trash_rule_in_the_same_folder_are_both_held`: xảy ra khi người dùng đã chuyển cache của `uv` sang chỗ mà phép kiểm tra lúc build không biết tới.
  - `an_overlap_with_a_held_item_is_still_held`: luật đầu có ứng dụng đang chạy, luật sau trỏ vào cùng thư mục, thì cả hai là `Overlaps`, vì lý do này đứng trước `AppRunning`.
  - `does_not_measure_a_partial_command`: `partial` thì không gọi `measure`.
  - `lists_large_unknown_folders_only`: ba thư mục con của `cache_roots` gồm 317 MB không rõ, 40 MB không rõ, và thư mục cha của một target. Chỉ mục đầu xuất hiện. Ngưỡng là 100 MB.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code theo sơ đồ `scan` trong `call-flow.md`. Khi có nhiều lý do giữ, lấy theo thứ tự: `Refused`, `Unreadable`, `Overlaps`, `ToolMissing`, `PrecheckFailed`, `NotVerified`, `AppRunning`. `Unrecognized` chỉ có `PathBuf`, không có `ApprovedPath`, nên không thể đưa vào kế hoạch xoá. `survey` chạy hai lượt: lượt đầu tìm vị trí và đọc thông tin mọi đường dẫn, lượt sau mới xét từng luật. So trùng bằng `Path::starts_with` theo cả hai chiều trên mọi đường dẫn đã đọc thông tin, kể cả bị từ chối và kể cả trong cùng một luật. Lý do: `Usage` không biết một file bị đếm hai lần, nên hai target chồng nhau sẽ báo quá dung lượng.
- [x] **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(core): survey caches through ports`.

### Task 6: Đọc thông tin đường dẫn và danh sách bảo vệ

**Files:** Create: `crates/platform/src/macos/{mod.rs,paths.rs}`, `crates/platform/src/lib.rs`

**Interfaces:** Produces: `paths::MacPaths { home: PathBuf }: PathInspector`. `pub fn policy_for(home: &Path) -> Result<Policy, PortError>`, trong đó home được `canonicalize` trước.

`protected`, tính từ home: `Documents`, `Desktop`, `Downloads`, `Pictures`, `Movies`, `Music`, `.ssh`, `.gnupg`, `.Trash`, và trong `Library`: `Application Support`, `CloudStorage`, `Mobile Documents`, `Keychains`, `Mail`, `Messages`, `Containers`, `Group Containers`, `Preferences`. Thêm ba chỗ có dữ liệu thật nằm trong thư mục cache: `Library/Caches/JetBrains` (có `LocalHistory`, lịch sử sửa code cục bộ), `.cache/huggingface/token` và `.cache/huggingface/stored_tokens` (token đăng nhập). Mục nào là symlink, hoặc nằm sau symlink, thì `policy_for` bảo vệ thêm cả thư mục thật mà nó trỏ tới, nếu thư mục đó nằm trong home. `cache_roots`: `Library/Caches`, `.cache`. `cache_folders`: `.npm/_cacache`, `Library/pnpm/store`, `.cargo/registry/cache`, `.cargo/registry/src`. Danh sách này nằm trong code, nên một file luật không thể tự mở rộng nơi được xoá.

- [x] **Bước 1: Viết test** trong thư mục tạm. Trên macOS thư mục tạm nằm sau symlink `/var`, nên các test này cũng thử trường hợp home đi qua symlink:
  - `accepts_a_home_with_accents_and_spaces`: home giả `Hương Bùi`, `approve(facts(cache))` là `Ok`.
  - `reports_the_on_disk_spelling`: hỏi `library/caches/x`, nhận `Library/Caches/x`.
  - `flags_a_cache_moved_away_with_a_symlink`: `Library/Caches/X` là symlink thì `crosses_symlink` đúng, và `approve` trả `Symlink`.
  - `flags_a_symlinked_parent`: `Library/Caches` là symlink.
  - `protects_user_data_kept_inside_caches`: `Library/Caches/JetBrains/IdeaIC/LocalHistory`, `Library/Caches/JetBrains` và `.cache/huggingface` đều bị từ chối với lý do `Protected`; `.cache/huggingface/hub` thì không phải `Protected`.
  - `protects_the_folder_behind_a_linked_entry`: `Library/Caches/JetBrains` là symlink tới `.cache/jb` thì `.cache/jb` cũng bị từ chối với lý do `Protected`.
  - `policy_paths_are_absolute`: mọi mục của `protected`, `cache_roots` và `cache_folders` nằm trong home đã `canonicalize`.
  - `ignores_symlinks_above_home`
  - `missing_path_is_not_found`: `PortError::NotFound`.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. `crosses_symlink` xét bằng `symlink_metadata` từng thành phần **dưới** home, trước khi `canonicalize`. **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(platform): read path facts and the protected list`.

### Task 7: Tìm vị trí cache

**Files:** Create: `crates/platform/src/tools.rs`, `crates/platform/src/macos/locator.rs`

**Interfaces:** Produces:

```rust
// tools.rs
#[derive(Clone)] pub struct Tools { pub home: PathBuf, pub search_path: OsString }
impl Tools {
    pub fn resolve(&self, program: &str) -> Result<PathBuf, PortError>;                     // ToolMissing; absolute paths are used as given
    pub fn capture(&self, command: &OwnerCommand, limit: Duration) -> Result<String, PortError>;
}
// locator.rs
pub struct MacLocator { pub home: PathBuf, pub tools: Tools }                               // impl CacheLocator
```

- [x] **Bước 1: Viết test**, công cụ giả là script shell trong thư mục tạm:
  - `expands_one_star_level`: `Firefox/Profiles/*/cache2` với hai profile, một profile không có `cache2`. Nhận đúng một đường dẫn.
  - `returns_nothing_when_the_folder_is_absent`
  - `takes_the_path_from_noisy_output`: script in `npm warn something`, rồi đường dẫn, rồi dòng trống. Nhận đúng đường dẫn.
  - `rejects_output_without_an_absolute_path`: trả `Other`, không trả đường dẫn.
  - `appends_the_subdir`: `_cacache`.
  - `runs_tools_from_home`: script in `$PWD`, nhận home. Lý do: `.npmrc` hay `uv.toml` ở thư mục hiện tại có thể đổi câu trả lời.
  - `asks_tools_without_letting_them_write`: script in biến môi trường, phải thấy `npm_config_logs_dir=/dev/null`, `npm_config_update_notifier=false`, `PYTHONDONTWRITEBYTECODE=1`. Để `pnpm` không tự tải phiên bản khác của nó: `COREPACK_ENABLE_NETWORK=0`, `pnpm_config_pm_on_fail=ignore`, `pnpm` bản 11 trở về trước phải ghi file tạm mới trả lời được nên bị giữ lại; lỗi phải nói rõ là công cụ được hỏi ở nơi không được ghi.
  - `a_tool_that_is_asked_cannot_change_files`, `a_tool_that_is_asked_has_no_network`, `does_not_run_a_tool_without_the_sandbox`: mọi câu hỏi chạy qua `/usr/bin/sandbox-exec`, macOS từ chối mọi thao tác ghi và kết nối mạng. Lý do: `pnpm store path` tạo rồi xoá file tạm, `npm config get cache` tạo thư mục cache, và không có biến môi trường nào tắt được. Không có `sandbox-exec` thì báo lỗi, không chạy trực tiếp.
  - `does_not_open_the_developer_tools_dialog`: `/usr/bin/pip3` là chương trình chuyển tiếp của Xcode. Máy chưa cài công cụ lập trình (`/usr/bin/xcode-select -p` báo lỗi) thì chạy nó sẽ mở hộp thoại cài đặt, nên coi như `ToolMissing`.
  - `rejects_an_ambiguous_answer`: hai dòng bắt đầu bằng `/` thì trả `Other`, không đoán.
  - `ignores_relative_entries_in_path`: `PATH` chứa `.` thì không tìm ở đó.
  - `stops_a_tool_that_hangs`: script `sleep 30`, giới hạn 2 giây, trả `TimedOut` trong dưới 5 giây, và cả nhóm tiến trình đã bị dừng, vì `npm` chạy tiếp `node`.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. Câu trả lời phải có đúng một dòng bắt đầu bằng `/`, là dòng không trống cuối cùng, và mã thoát là 0. Giới hạn khi hỏi vị trí là 10 giây. `stdin` là null. **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(platform): locate caches from paths or their owner tool`.

### Task 8: Quét song song và các cổng đọc còn lại

**Files:** Create: `crates/platform/src/macos/{bulk,meter,apps,space,prechecks}.rs`, `crates/platform/tests/support/mod.rs`, `crates/platform/tests/reclaim.rs`

**Interfaces:** Produces:

```rust
// bulk.rs: the only file with unsafe for scanning
pub struct Entry { pub name: OsString, pub kind: EntryKind, pub device: u64, pub record: Option<FileRecord> }
pub enum EntryKind { Folder, File, Unreadable }
pub fn read_folder(folder: &File, buffer: &mut Vec<u8>, entries: &mut Vec<Entry>) -> Result<(), PortError>;   // clears `entries` first
// others: MacMeter { threads: usize }, MacApps, MacSpace { home, tools }, MacPrechecks { env_link_mode: Option<String>, config_files: Vec<PathBuf> }
// lib.rs
impl MacPlatform {
    pub fn new(home: &Path, search_path: OsString) -> Result<Self, PortError>;
    pub fn with_apps(self, apps: Box<dyn RunningApps>) -> Self;    // tests only: `cargo` always runs during `cargo test`
    pub fn policy(&self) -> &Policy;
    pub fn read_ports(&self) -> ReadPorts<'_>;
}
```

Thứ tự thuộc tính trong bộ đệm: độ dài (u32), `attribute_set_t` trả về, `ERROR` nếu có, `NAME`, `DEVID`, `OBJTYPE`, `FILEID`, rồi của file: `LINKCOUNT` (u32), `ALLOCSIZE` (i64), rồi mở rộng: `PRIVATESIZE` (i64), `CLONEID` (u64), `CLONE_REFCNT` (u32). Các trường xếp liền nhau, không căn 8 byte. Trường nào không có trong tập trả về thì không có trong bộ đệm. `libc` 0.2 thiếu `ATTR_CMNEXT_CLONEID = 0x100` và `ATTR_CMNEXT_CLONE_REFCNT = 0x1000` thì tự khai báo, kèm nguồn `man 2 getattrlist`.

Làm thành ba lượt, mỗi lượt có commit và review riêng: **8a** gồm `bulk.rs`, `meter.rs` và test trên ổ ảo; **8b** gồm `apps.rs`, `space.rs`, `prechecks.rs` và `MacPlatform`; **8c** là bước 6, thêm sau khi review 8b tìm ra trường hợp có thật.

- [x] **Bước 1: Viết test đơn vị:**
  - `inode_links_and_size_match_metadata`: so với `std::fs::metadata` cho 50 file.
  - `reads_a_folder_with_5000_files`: đủ 5000, không trùng.
  - `does_not_follow_symlinks`, `counts_unreadable_folders` (`chmod 000`), `finds_a_git_folder`.
  - `finds_a_worktree_and_a_bare_repository`: `.git` là file (worktree, submodule), `.GIT`, và thư mục chứa cả `HEAD`, `objects`, `refs` đều được coi là repo.
  - `does_not_enter_another_volume`: ổ khác gắn bên trong thì không đi vào và tính vào `unreadable`, vì trong đó có thể có repo.
  - `survives_files_vanishing_during_the_scan`: một luồng xoá file trong lúc quét, kết quả là `Ok`.
  - `detects_a_running_program`: tên file chạy của chính test là đúng, `NoSuch.app` là sai.
  - `detects_a_script_behind_its_interpreter`: chạy `python3 <tạm>/npm` và `python3 -m fakepip` (script ngủ vài giây), hỏi `npm` và `fakepip` đều đúng. Lý do: `npm`, `pnpm`, `pip3` chạy bên trong `node` hoặc `python`, nên tên file chạy không cho biết gì.
  - `detects_a_tool_that_renames_itself`: script `node` đặt `process.title = "npm install x"` như `npm` thật vẫn làm. Khi đó các tham số còn lại bị xoá trắng, nên phải xét từ đầu tiên của tham số thứ nhất.
  - `uv_symlink_mode_fails_the_precheck`: qua biến `UV_LINK_MODE`, và qua `link-mode = "symlink"` trong `~/.config/uv/uv.toml`. Không có cấu hình thì qua.
- [x] **Bước 2: Viết test tích hợp trên ổ ảo.** `ApfsImage::new(name)` tạo ổ APFS thưa 1 GB bằng `hdiutil` trong thư mục tạm, gắn với `-nobrowse`, và tháo ra khi `Drop`. Mỗi ca dùng một ổ riêng nên chạy song song được. Năm ca là năm dòng trong bảng APFS của bản thiết kế, mỗi ca đo `statfs` trước và sau khi xoá:

```rust
let predicted = meter.measure(&approved).unwrap().usage.reclaimable();
let freed = image.freed_by(|| fs::remove_dir_all(&selected).unwrap());
assert!(freed + 4 * MIB >= predicted.at_least.0, "at_least must never exceed what is freed");
if !has_edited_clone { assert!(freed.abs_diff(predicted.likely.0) <= max(4 * MIB, freed / 100)); }
```

- [x] **Bước 3:** Thấy lỗi. **Bước 4: Viết code.**
  - `meter`: hàng đợi thư mục dùng chung (`Mutex` và `Condvar`), `min(6, số nhân)` luồng, bộ đệm 256 KB mỗi luồng. Mỗi luồng có `Usage` riêng, gộp ở cuối. Mở thư mục với `O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC`. Khác `device` thì không đi vào. Gặp `ERANGE` thì gấp đôi bộ đệm rồi đọc lại thư mục đó từ đầu, xoá các `entries` đã gom dở. `FileRecord.clone` chỉ là `Some` khi số bản lớn hơn 1: trên APFS mọi file đều có clone id, nên nếu giữ cả số bản bằng 1 thì `Usage` có thể phải nhớ từng file một.
  - `survey` trong `core`: `NotFound` từ `measure` thì bỏ qua đường dẫn đó như `NotFound` từ `facts`, vì cache có thể biến mất giữa lúc quét.
  - `apps`: `proc_listallpids` và `proc_pidpath`. Tên có đuôi `.app` khớp với một thành phần bất kỳ của đường dẫn. Tên khác khớp với tên file chạy. Nếu file chạy là `node`, `bun`, `deno` hoặc `python*` thì đọc thêm tham số qua `sysctl KERN_PROCARGS2`, và khớp với một trong ba thứ: từ đầu tiên của tham số thứ nhất, tham số đứng sau `-m`, hoặc tên file (bỏ phần mở rộng) của mọi tham số không bắt đầu bằng `-`. Tên theo sau bởi `-` cũng khớp: `rust-analyzer-2026-12-21` do Zed cài, `npm-cli.js` do `npm` tự gọi. Tên có đuôi `.app` thì phải khớp chính xác. So cả đường dẫn lẫn tên tiến trình (`pbi_name`): khi một file có nhiều hard link, như `pnpm`, `pn`, `pnpx`, `pnx`, macOS trả đường dẫn của tên được tra cứu gần nhất, không phải tên lúc khởi động. Tiến trình của người dùng khác không đọc được thì bỏ qua.
  - `space`: `statfs`, `f_bavail * f_bsize`. Snapshot: `/usr/bin/tmutil listlocalsnapshots <ổ chứa home>`, có dòng nào khác dòng tiêu đề là có, vì tool sao lưu khác cũng tạo snapshot. Không hỏi được thì coi như có, để không hiện "likely".
- [x] **Bước 5:** Test qua, bộ kiểm tra. Commit 8a: `fix(core): skip a cache that vanishes before it is measured`, `feat(platform): scan folders in parallel with clone data`. Commit 8b: `feat(platform): see running apps, snapshots and prechecks`.
- [x] **Bước 6 (8c): Giữ lại cache mà một chương trình đang chạy từ trong đó.** Ví dụ có thật: `uvx` cài công cụ vào `~/.cache/uv/archive-v0/<mã>/` rồi chạy `bin/python` ở đó. `bin/python` là symlink, nên đường dẫn file chạy lại nằm ở `~/.local/share/uv/python/`, và không tiến trình nào tên là `uv`. Chỉ tham số cho thấy nó dùng cache. Trình duyệt của Playwright thì ngược lại: file chạy nằm ngay trong cache, dưới nhiều tên khác nhau.
  - Cổng: `RunningApps` có thêm `fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError>`. Đúng khi file chạy của một tiến trình nằm trong một thư mục, hoặc khi một tham số của tiến trình thuộc người dùng này có chứa đường dẫn của thư mục đó, theo sau là `/` hoặc hết tham số (nên `--dir=<đường dẫn>` cũng tính). Đường dẫn lúc khởi động mà `KERN_PROCARGS2` giữ trước các tham số cũng tính, vì chương trình có thể ghi tiêu đề đè lên tham số. Python cài qua Homebrew, python.org hay Apple thay cả đường dẫn đó lẫn tham số đầu tiên bằng đường dẫn của `Python.app`, chỉ để lại biến `__PYVENV_LAUNCHER__`, nên giá trị của biến này cũng tính. Không xét biến môi trường nào khác. So không phân biệt hoa thường ASCII. Bỏ qua chính tiến trình đang hỏi. Không đọc được thì báo lỗi, theo đúng quy tắc của `any_running`.
  - `Hold::InUse`, đứng sau `AppRunning`. `survey` hỏi cho mọi mục có `targets`, và lỗi được coi là đang dùng.
  - Test `core`: `holds_a_cache_that_a_program_runs_from`, `holds_when_it_cannot_tell_whether_a_program_runs_from_it`, `does_not_ask_without_targets`, `running_app_is_reported_before_in_use`.
  - Test `platform`: `sees_a_program_inside_the_folder`, `sees_an_interpreter_started_through_a_link_in_the_folder`, `sees_a_folder_named_in_an_option`, `does_not_take_a_longer_name_for_the_folder` (`/x/uv-old` không phải `/x/uv`), `ignores_the_process_that_asks`.
  - Commit: `feat(core): hold a cache that a program runs from`.

### Task 9: Lệnh `scan` và `explain`

**Files:** Create: `crates/cli/src/{main,lib,args,render}.rs`, `crates/cli/src/commands/{mod,scan,explain}.rs`, `crates/cli/tests/scan.rs`

**Interfaces:** Produces: `render::{survey, item, rule}(out: &mut dyn Write, ...) -> io::Result<()>`; `commands::scan::run(args: &ScanArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError>`; `Console<'a> { pub out: &'a mut dyn Write, pub interactive: bool }`; `struct App { pub rules: Vec<Rule>, pub platform: MacPlatform }`; `desilt::run(args: Args, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError>`. `enum AppError { Usage(String), Platform(PortError), Output(io::Error) }`, trong đó `Usage` ra mã 2, còn lại ra mã 1. `main` chỉ đọc môi trường rồi gọi `desilt::run`, để test gọi được cùng đường đi với ứng dụng giả. Mã thoát: 0 xong, 1 lệnh thất bại, 2 sai tham số, 3 có mục bị bỏ qua hoặc lỗi (chỉ `clean`).

**Chữ và thứ tự in ra:**

- Luật được sắp theo nhóm rồi theo tên trước khi gọi `survey`, để in dần theo nhóm. Độ rộng cột tính từ tên các luật, không chờ kết quả.
- Lý do giữ lại, in sau dung lượng. Câu nào cũng phải đúng cả khi cổng trả lỗi, vì không biết được tính là có:

| `Hold` | `reason` trong JSON | Câu in ra |
|---|---|---|
| `AppRunning` | `app_running` | `skipped while <tên trong running, bỏ .app, nối bằng " or "> is running`, quá ba tên thì `skipped while <tên đầu> or a related program is running` |
| `InUse` | `in_use` | `skipped while a program runs from this folder` |
| `Refused` | `refused` | theo từng lý do: `Protected` là `skipped: this folder is protected`, `Symlink` là `skipped: it is a link to another place`, `ContainsRepository` là `skipped: it holds a Git repository`, các lý do khác tương tự |
| `Unreadable` | `unreadable` | `skipped: N entries inside could not be read`, không có số đếm thì `skipped: not everything in it could be read` |
| `Overlaps(id)` | `overlaps` | `skipped: shares a folder with <tên luật kia>` |
| `PrecheckFailed` | `precheck_failed` | theo từng phép kiểm tra: `skipped: uv may be set to link packages into its cache`, `skipped: it may hold fuzzing inputs, which Go keeps`, `skipped: it needs pnpm 12.23 or later, which could not be confirmed` |
| `NotVerified` | `not_verified` | `shown only: removing it has not been tested yet` |
| `ToolFailed(tool, lỗi)` | `tool_failed` | `skipped: npm did not say where its cache is: <lỗi>`. Công cụ có cài nhưng hỏi không được: báo lỗi, quá giờ, hoặc trả lời không hiểu được |
| `ToolMissing(tool)` | `tool_missing` | không in thành mục, gộp vào một dòng cuối: `Not checked, not installed: npm, pnpm` |

- Mọi dung lượng làm tròn xuống, vì "at least" là lời hứa. Phần chưa đo chính xác ghi `up to N more, not measured exactly`.
- JSON: mỗi mục có thêm `unreadable` (số mục không đọc được) và `unmeasured` (byte).
- JSON: `hold` là `null` hoặc `{reason, message}`. Chỉ in một lần khi quét xong. Đường dẫn giữ đầy đủ.
- Bản in cho người đọc: thư mục home viết là `~`, ký tự điều khiển trong tên lấy từ đĩa được viết thành mã thoát, để một tên file không thể điều khiển terminal.
- `likely` phụ thuộc snapshot, mà `Survey` chỉ biết ở cuối. Vì vậy tách thành `pub fn has_snapshots(read: &ReadPorts<'_>) -> bool` trong `core` (lỗi tính là có), gọi trước `survey`, và bỏ trường `Survey::has_snapshots`.
- Mục nào được chọn sẵn do `core` quyết định, để `scan` và `clean` giống nhau: `Item::is_preselected`, đúng khi luật là SAFE, không bị giữ, và xoá thì lấy lại được gì đó. Cache rỗng hoặc toàn dữ liệu dùng chung với file bên ngoài thì không chọn sẵn.
- `size_for_display` trả `DisplaySize { size, unreadable }`. Có phần không đọc được thì dòng đó ghi thêm `, not everything in it could be read`.

- [x] **Bước 1: Viết test**, chạy binary với `HOME` là thư mục tạm và `PATH` chỉ có công cụ giả:
  - `prints_groups_like_the_design`: có `SAFE: comes back by itself`, `REBUILD: you may have to download or build again`, `NOT RECOGNIZED: shown only, never deleted`, và dòng `Selected: at least`.
  - `says_why_an_item_is_held`: có câu cho từng giá trị của `Hold`. Kiểm tra bằng test đơn vị của `render`.
  - `shows_likely_and_du_only_when_they_matter`: `likely` hiện khi hơn `at_least` ít nhất 50 MB và 10%. `du says` hiện khi `allocated` gấp đôi `likely` trở lên.
  - `hides_likely_when_there_are_snapshots`: thay bằng câu `more may return when snapshots expire`.
  - `partial_commands_show_unknown_until_run`, và không cộng vào `Selected`.
  - `labels_unmeasured_bytes_as_an_estimate`, và không cộng vào `Selected`.
  - `says_how_many_folders_could_not_be_read`
  - `json_has_stable_fields`: `items[].{id,tier,at_least,likely,hold,paths}`, `unrecognized[].{path,size}`, đơn vị byte.
  - `personal_adds_downloads_and_trash_or_says_no_access`
  - `a_closed_pipe_is_not_an_error`: đóng `stdout` sau dòng đầu, mã thoát 0, `stderr` rỗng.
  - `explain_prints_source_and_cost`. `explain_unknown_id_lists_known_ids`, mã 2.
  - `scan_changes_nothing`: so danh sách file, kích thước và `mtime` của home giả trước và sau.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. Mọi chữ in qua `writeln!(out, ...)?`, không dùng `println!`. `main` đổi `BrokenPipe` thành mã 0. Không có lệnh con thì chạy `scan`. **Bước 4:** Test qua, bộ kiểm tra.
- [x] **Bước 5: Chứng minh `scan` chỉ đọc với công cụ thật.** Chạy binary với `HOME` là một thư mục tạm rỗng và `PATH` thật: sau khi chạy, thư mục đó không có file hay thư mục nào, và thời gian sửa đổi của nó không đổi.
- [x] **Bước 6: Đo trên máy thật** (chỉ chạy sau khi bước 5 đạt, chỉ đọc): `cargo build --release`, rồi `/usr/bin/time -l target/release/desilt scan`. Đạt khi dưới 15 giây, `maximum resident set size` dưới 150 MB, binary dưới 10 MB. Ghi số vào nội dung commit. Không đạt thì dừng và báo, không nới giới hạn.
- [x] **Bước 7:** Commit `feat(cli): add scan and explain`.

### Task 10: Bộ luật đầu tiên

**Files:** Create: `rules/macos/<id>/{rule.toml,fixture.toml}` cho 9 luật còn lại, `crates/platform/tests/rules.rs`

| id | Nhóm | Vị trí | Hành động | `running` |
|---|---|---|---|---|
| `chrome-cache` | safe | `{user_caches}/Google/Chrome` | trash | `Google Chrome.app` |
| `brave-cache` | safe | `{user_caches}/BraveSoftware/Brave-Browser` | trash | `Brave Browser.app` |
| `firefox-cache` | safe | `{user_caches}/Firefox/Profiles/*/cache2` | trash | `Firefox.app`, `Firefox Developer Edition.app`, `Firefox Nightly.app` |
| `uv-cache` | rebuild | hỏi `uv cache dir` | `uv cache clean` | `uv`, `uvx` |
| `npm-cache` | safe | hỏi `npm config get cache`, `subdir = "_cacache"` | `npm cache clean --force` | `npm`, `npx` |
| `pip-cache` | safe | hỏi `pip3 cache dir` | `pip3 cache purge` | `pip3`, `pip` |
| `pnpm-store` | rebuild (`safe` cho tới Task 15) | hỏi `pnpm store path` | `pnpm store prune`, `partial = true` | `pnpm`, `pn`, `pnpx`, `pnx` |
| `cargo-registry` | safe | `{home}/.cargo/registry/cache`, `{home}/.cargo/registry/src` | trash | `cargo`, `rust-analyzer` |
| `playwright-browsers` | rebuild | `{user_caches}/ms-playwright/` với `chromium-*`, `chromium_headless_shell-*`, `firefox-*`, `webkit-*`, `ffmpeg-*` | trash, `after = "npx playwright install"` | `playwright`, `oopBrowserDownload`, `oopDownloadBrowserMain`, `chrome-headless-shell`, `Google Chrome for Testing.app`, `Chromium.app`, `Nightly.app`, `Playwright.app` |

Một cấp thư mục trong luật được viết là `tên-*`: phần đầu cố định, kết thúc bằng `-` hoặc `_`, rồi một dấu `*` ở cuối. Nhờ vậy luật Playwright chỉ lấy trình duyệt, không lấy hồ sơ đã đăng nhập nằm cạnh đó (`mcp-*-profile`, `daemon/`).

Nguồn lấy từ mục 6 của bản thiết kế. `uv-cache` có `precheck = "uv-link-mode-not-symlink"`, và `allow_git`, vì uv giữ bản sao của các dependency lấy từ Git trong `git-v0`, không ai làm việc trong đó. Chữ của `pnpm-store` nói rõ cần pnpm 12.23 trở lên, và `precheck = "pnpm-12.23-or-later"` giữ lại các bản cũ hơn (thêm ở Task 15).

- [x] **Bước 1: Viết `every_rule_keeps_what_must_stay`:** với mỗi luật, tạo mọi đường dẫn của `fixture.toml` trong home tạm, chạy `survey`. Luật dạng `trash`: mọi `must_go` nằm trong một target, không `must_stay` nào nằm trong target nào. Luật dạng `command`: công cụ giả trả vị trí trong home tạm, target phải đúng vị trí đó. Luật thiếu `fixture.toml`, hoặc thiếu `must_go` hay `must_stay`, thì test thất bại.
  Thêm `no_two_rules_overlap`: `survey` với mọi luật trên một home chuẩn không có mục nào bị giữ vì `Overlaps`.
- [x] **Bước 2:** Viết luật. `must_stay` bắt buộc có: `Bookmarks`, `Login Data` và `Cookies` của từng trình duyệt trong `Application Support`; `.cargo/bin/x`, `.cargo/registry/index/x`, `.cargo/.crates.toml`; `Library/pnpm/global/x`, `Library/pnpm/bin/x`; `.npm/_npx/x`; `Library/Caches/Firefox/Profiles/p/activity-stream.x.json`.
- [x] **Bước 3:** Cả 10 luật để `verified = "pending"`. Chúng được thử xoá thật ở Task 15, không phải trên máy này.
- [x] **Bước 4:** Bộ kiểm tra. Mỗi luật một commit `rule(<id>): add ...`. `feat/scan` chưa gộp vào `main`: `git-workflow.md` đòi CI xanh và một PR đọc trên GitHub, cả hai chỉ có từ Task 15. `feat/clean` tách từ `feat/scan`.

---

# Giai đoạn 2: `clean` (nhánh `feat/clean`)

### Task 11: Kế hoạch và thực hiện

**Files:** Create: `crates/core/src/{plan,clean}.rs`, `crates/core/tests/clean.rs`. Modify: `crates/core/src/ports.rs`

**Interfaces:** Produces:

```rust
pub enum Removal { Trash, Permanent }
pub enum Operation { Trash, Delete, Command(OwnerCommand) }
pub struct Step { pub rule: Rule, pub operation: Operation, pub target: ApprovedPath, pub expected: Option<Reclaimable> }   // None when partial
pub struct Plan { pub steps: Vec<Step>, pub expected: Reclaimable }
pub enum Status { Done, Skipped(Hold), Failed(PortError) }
pub struct Outcome { pub rule: RuleId, pub target: ApprovedPath, pub status: Status }
pub fn preselected(survey: &Survey) -> Vec<RuleId>;                                    // the ids of the items with `is_preselected`
pub fn build(survey: &Survey, chosen: &[RuleId], removal: Removal) -> Plan;
pub fn execute(plan: Plan, policy: &Policy, read: &ReadPorts<'_>, write: &WritePorts<'_>) -> Vec<Outcome>;
// ports.rs
pub trait Remover { fn trash_contents(&self, target: ClearedPath) -> Result<(), PortError>; fn delete_contents(&self, target: ClearedPath) -> Result<(), PortError>; }
pub trait ToolRunner { fn run(&self, command: &OwnerCommand, target: ClearedPath) -> Result<(), PortError>; }
pub trait Journal { fn started(&self, step: &Step) -> Result<(), PortError>; fn finished(&self, outcome: &Outcome); }
pub struct WritePorts<'a> { remover, tools, journal }                                  // each: &'a dyn Trait
```

- [x] **Bước 1: Viết test:**
  - `building_a_plan_removes_nothing`
  - `a_held_item_never_enters_a_plan`, kể cả khi được nêu tên trong `chosen`. Mục bị giữ vẫn có `targets` (ví dụ mục chứa repo git), nên phải xét `hold`, không xét `targets`.
  - `the_total_counts_a_clone_group_shared_by_two_items`
  - `permanent_changes_trash_but_not_owner_commands`
  - `skips_a_path_replaced_after_the_scan`, `skips_an_app_opened_after_the_scan`, `removes_nothing_when_the_log_cannot_be_written`: cổng xoá không được gọi.
  - `one_failure_does_not_stop_the_rest`
  - `skips_a_repository_made_after_the_scan`, `skips_a_program_started_from_the_cache_after_the_scan`, `skips_a_precheck_that_no_longer_passes`
  - `skips_a_tool_that_now_names_another_folder`: luật dạng `command` hỏi lại công cụ ngay trước khi dọn, và facts đọc từ câu trả lời mới. Người dùng có thể để màn hình xác nhận mở cả giờ, còn lệnh dọn thì luôn chạy trên chỗ công cụ đang dùng.
  - `walks_a_folder_again_only_when_a_repository_would_hold_it`: chỉ luật `trash` không có `allow_git` mới phải đo lại.
  - `checks_the_path_after_writing_the_log_and_right_before_removal`: cổng giả ghi thứ tự gọi. Luật `trash`: `measure, running, running_from, started, facts, trash, finished`. Luật `command`: `precheck` nếu có, `running, running_from, locate, started, facts, run, finished`. Đo lại đứng đầu vì có thể mất vài giây.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết theo sơ đồ `clean` trong `call-flow.md`. **Bước 4:** Test qua. Thêm doc-test `compile_fail` cho việc gọi `remover` từ `ReadPorts`. Bộ kiểm tra. Commit `feat(core): plan and execute removals`.

### Task 12: Xoá và đưa vào Trash

**Files:** Create: `crates/platform/src/remover.rs`, `crates/platform/src/macos/{trash,account}.rs`, `crates/platform/tests/remover.rs`

**Interfaces:** Produces: `pub struct FsRemover;` hiện thực `Remover`.

- [x] **Bước 1: Viết test:**
  - `delete_keeps_the_cache_folder_itself`
  - `delete_removes_a_symlink_but_not_what_it_points_to`: symlink bên trong cache trỏ ra một thư mục ngoài, thư mục đó còn nguyên.
  - `delete_reports_a_file_it_cannot_remove`: thư mục con `chmod 500`, trả `Err`, các mục cùng cấp khác vẫn bị xoá.
  - Trên `ApfsImage`: `trash_moves_content_to_the_volume_trash`. File biến mất khỏi cache và có mặt trong `.Trashes/<uid>/` của ổ ảo. Symlink bên trong thì chính nó vào Trash, thứ nó trỏ tới còn nguyên.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. Trash gọi thẳng `NSFileManager.trashItemAtURL` qua `objc2-foundation` (MIT), trong `crates/platform/src/macos/trash.rs`. Không đi qua Finder, vì macOS sẽ hỏi quyền. Không dùng thư viện `trash` như dự định ban đầu: tác giả đã ngừng bảo trì và khoá kho mã ngày 2026-12-13. Xoá thẳng: với từng mục con, file và symlink dùng `remove_file`, thư mục dùng `remove_dir_all` (thư viện chuẩn không đi theo symlink). Cả hai đối chiếu lại `identity()` trước **mỗi** mục con và dừng khi thấy khác, vì cả lượt xoá có thể mất vài phút. Mục con có ổ đĩa khác gắn bên trong thì không xoá: `remove_dir_all` sẽ đi vào và xoá dữ liệu trên ổ đó.
  Thùng rác của một file là của **ổ đĩa** chứa nó, nên một thư mục tạm trên ổ chính sẽ vào Trash thật của người dùng. Vì vậy bản debug từ chối `trash_contents` khi thư mục nằm cùng ổ với home của tài khoản. Phép so sánh là một hàm thuần, nhận hai mã ổ đĩa và được test riêng: không test nào được gọi `trash_contents` trên ổ chính để xem nó có từ chối không, vì khoá hỏng thì file sẽ vào Trash thật. Home của tài khoản lấy từ `getpwuid`, không từ biến `HOME`, vì test đổi biến đó.
  Test trên `ApfsImage` là `#[ignore]`. Trên máy phát triển nó chỉ chạy trong `sandbox-exec` cấm ghi vào `~/.Trash`.
  Một mục không xoá được không làm dừng các mục còn lại. Lỗi trả về nêu số mục còn lại và lý do đầu tiên.
- [x] **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(platform): remove cache contents or move them to Trash`.

### Task 13: Chạy lệnh chính chủ và ghi log

**Files:** Create: `crates/platform/src/journal.rs`. Modify: `crates/platform/src/{tools,lib}.rs`

**Interfaces:** Produces: `impl ToolRunner for Tools`. `FileJournal::open(folder: &Path) -> Result<FileJournal, PortError>`. `MacPlatform::tool_path(&self, program: &str) -> Result<PathBuf, PortError>` để màn hình xác nhận hiện đường dẫn đầy đủ. `MacPlatform::open_writers(&self) -> Result<Writers, PortError>` `Writers::ports(&self) -> WritePorts<'_>` và `Writers::policy(&self) -> &Policy`, đọc lại lúc `open_writers`.

- [x] **Bước 1: Viết test:**
  - `passes_exact_arguments_without_a_shell`: tham số `a b; $(x)` tới nơi nguyên vẹn.
  - `runs_only_a_command_that_cleans`: lệnh không có trong danh sách của `core` thì trả lỗi, chương trình không được khởi động.
  - `does_not_run_when_the_folder_was_replaced`: `identity()` khác với ổ đĩa thì trả lỗi, chương trình không được khởi động.
  - `writers_come_with_a_policy_read_after_the_scan`: tạo một symlink trong danh sách bảo vệ sau khi `MacPlatform` đã có, `Writers::policy()` biết nơi nó trỏ tới.
  - `a_non_zero_exit_is_a_failure_with_the_last_error_line`
  - `writes_one_json_line_per_event`: dòng `started` có `at` (giây Unix), `event`, `rule`, `path`, `operation`, `at_least`; dòng `finished` có `at`, `event`, `rule`, `path`, `status` (`done`, `skipped`, `failed`) và `reason`. Mỗi dòng đọc lại được bằng `serde_json`.
  - `appends_to_an_existing_log`
  - `opening_fails_when_the_folder_is_read_only`
  - `debug_builds_refuse_to_open_writers_for_the_real_home`: `MacPlatform` giữ thêm `account_home`, `new` lấy từ `getpwuid` chứ không từ biến `HOME`. Test đặt `account_home` trùng với home **tạm** của nó, nên dù khoá này hỏng thì cũng không ghi gì vào home thật. Trả `Err` và không tạo file log. Nhờ vậy một lần chạy nhầm khi đang phát triển cũng không xoá được gì.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. `open_writers` từ chối home thật khi `cfg!(debug_assertions)`. Lệnh dọn cũng chạy từ home như lúc hỏi vị trí, để hai lần nói về cùng một cache. Log tại `~/Library/Logs/desilt/operations.jsonl`, quyền `0600`. Giới hạn cho lệnh dọn là 10 phút. Hết giờ thì dừng tiến trình con và trả `TimedOut`. Lệnh dọn không chạy trong sandbox, vì nó phải ghi được, và ở **cùng** nhóm tiến trình với `desilt`, để Ctrl-C dừng cả hai thay vì để nó chạy ngầm. Bỏ `stdout`, giữ dòng cuối của `stderr` cho thông báo lỗi. Riêng `npm` thì lấy dòng lỗi đầu tiên (`npm error code EACCES`), vì các dòng cuối của nó là lời khuyên, có khi bảo chạy bằng quyền root. `open_writers` từ chối khi chạy bằng `sudo` (người dùng hiệu lực là 0) ở mọi bản build, trước khi tạo bất cứ thứ gì. **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(platform): run owner tools and keep a removal log`.

### Task 14: Lệnh `clean`

**Files:** Create: `crates/cli/src/prompt.rs`, `crates/cli/src/commands/clean.rs`, `crates/cli/tests/clean.rs`. Modify: `crates/cli/src/{args,render}.rs`

**Interfaces:** Consumes: `Console`, `MacPlatform::{with_apps, tool_path, open_writers}`. Produces: `commands::clean::run(args: &CleanArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError>`; `CleanArgs { dry_run: bool, only: Vec<String>, yes: bool, permanent: bool }`.

- [x] **Bước 1: Viết test** gọi `desilt::run` với home tạm, `with_apps` luôn trả lời "không chạy", luật `cargo-registry` lấy từ `embedded()` rồi đặt `verified` thành `Verified::On("test")` (mọi luật còn `pending` tới Task 15), và **luôn dùng `--permanent`** khi có xoá thật:
  - `dry_run_changes_nothing_and_writes_no_log`: in `Would delete`, đường dẫn đầy đủ, và `Nothing was changed.`
  - `dry_run_shows_the_full_tool_path_and_that_it_is_permanent`
  - `cleans_only_the_named_rule`
  - `yes_does_not_include_rebuild_rules`, `yes_with_only_includes_a_named_rebuild_rule`
  - `an_unknown_id_is_a_usage_error`: mã 2, liệt kê id hợp lệ.
  - `without_a_terminal_it_refuses_and_says_what_to_pass`: chạy binary thật, `stdin` không phải terminal, không có `--yes` và `--dry-run`. Mã 2, thông báo có `--yes`, xong trong dưới 5 giây.
  - `reports_predicted_and_measured_space`
  - `exit_code_is_3_when_something_was_skipped`
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. Luôn quét đủ mọi luật, kể cả khi có `--only`, vì lý do giữ `Overlaps` phụ thuộc vào các luật khác. `prompt::choose` dùng `dialoguer::MultiSelect` với `preselected` được chọn sẵn, mục bị giữ không nằm trong danh sách. `open_writers` chỉ được gọi sau khi đã xác nhận, và `execute` nhận `Writers::policy()`, không nhận policy lúc quét. Sau khi đưa vào Trash, in `Empty the Trash to get this space back.` và không in số đo trước và sau cho phần đó.
- [x] **Bước 4:** Test qua, bộ kiểm tra. Commit `feat(cli): add clean`.

### Task 14b: Bốn luật dọn bằng Trash

Bổ sung ngày 2026-12-26, người dùng đã đồng ý. Căn cứ: [nghiên cứu luật mới](2026-12-26-rule-research.md), mục 2.

**Files:** Create: `rules/macos/{homebrew-cache,cargo-git,gradle-cache,xcode-derived-data}/{rule,fixture}.toml`. Modify: `crates/platform/src/macos/paths.rs` (`CACHE_FOLDERS` và `EXPECTED_FOLDERS`), `crates/platform/src/macos/apps.rs` (`INTERPRETERS`)

| Luật | Nhóm | `location.paths` | `running` | `allow_git` |
|---|---|---|---|---|
| `homebrew-cache` | safe | `{user_caches}/Homebrew/downloads`, `{user_caches}/Homebrew/api`, `{user_caches}/Homebrew/api-source`, `{user_caches}/Homebrew/bootsnap` | `brew` | không có |
| `cargo-git` | rebuild | `{home}/.cargo/git/db`, `{home}/.cargo/git/checkouts` | `cargo`, `rust-analyzer` | `Cargo keeps its own clones of Git dependencies here, and nobody works in them` |
| `gradle-cache` | rebuild | `{home}/.gradle/caches`, `{home}/.gradle/wrapper/dists` | `java`, `studio`, `idea` | không có |
| `xcode-derived-data` | rebuild | `{home}/Library/Developer/Xcode/DerivedData` | `Xcode.app`, `Xcode-beta.app`, `xcodebuild` | `Xcode keeps its own clones of Swift packages here, and nobody works in them` |

Mọi luật: `action = "trash"`, `verified = "pending"`.

| Luật | `name` | `recreated_by` | `cost` | `source` |
|---|---|---|---|---|
| `homebrew-cache` | `Homebrew downloads` | `Homebrew downloads what it needs again when you install or update` | `Installing the same version again needs a network connection` | `https://github.com/Homebrew/brew/blob/main/Library/Homebrew/cmd/cleanup.rb` |
| `cargo-git` | `Cargo Git sources` | `Cargo clones them again on the next build` | `The next build takes longer and needs a network connection. A repository that is gone from its server cannot be fetched again` | `https://doc.rust-lang.org/cargo/guide/cargo-home.html` |
| `gradle-cache` | `Gradle caches` | `Gradle downloads or builds it again on the next build` | `The next build of every project takes much longer and needs a network connection. A dependency that is gone from its server cannot be fetched again` | `https://docs.gradle.org/current/userguide/directory_layout.html` |
| `xcode-derived-data` | `Xcode derived data` | `Xcode indexes a project again when you open it, and builds it again when you build` | `The next build of every project takes much longer, and needs a network connection if it uses Swift packages. Logs and test results of past runs, and packages that are gone from their server, do not come back` | `https://developer.apple.com/documentation/xcode-release-notes/xcode-26-release-notes` |

`must_stay` ít nhất phải có:
- `homebrew-cache`: `Library/Caches/Homebrew/Backup/bin/x`, `Library/Logs/Homebrew/x`, `Library/Caches/Homebrew-other/x`. Khi cài đè, Homebrew cất file có sẵn của người dùng vào `Backup` (`formula_installer.rb`), nên không được dọn cả thư mục.
- `cargo-git`: mọi mục `must_stay` của `cargo-registry` trừ hai mục `.cargo/git/*`, thêm `.cargo/registry/cache/x`, `.cargo/registry/src/x`, `.cargo/git/x`.
- `gradle-cache`: `.gradle/gradle.properties`, `.gradle/init.d/x.gradle`, `.gradle/jdks/x/bin/java`, `.gradle/daemon/9.6.1/x.log`, `.gradle/native/x`, `.gradle/wrapper/x`, `.m2/repository/x`.
- `xcode-derived-data`: `Library/Developer/Xcode/Archives/x`, `Library/Developer/Xcode/UserData/x`, `Library/Developer/Xcode/iOS DeviceSupport/x`, `Library/Developer/CoreSimulator/Devices/x`.

- [x] **Bước 1: Viết test.** `EXPECTED_FOLDERS` thêm đúng năm mục: `.cargo/git/db`, `.cargo/git/checkouts`, `.gradle/caches`, `.gradle/wrapper/dists`, `Library/Developer/Xcode/DerivedData`. Trong `apps.rs`, với bảng tiến trình giả: `brew` được thấy khi chạy là `/bin/bash -p /opt/homebrew/bin/brew install x`, là `/bin/bash -p /opt/homebrew/Library/Homebrew/brew.sh install x`, và là `ruby -W1 --disable=gems,rubyopt /opt/homebrew/Library/Homebrew/brew.rb install x`. `java` được thấy qua đường dẫn chương trình. Một `bash` chạy script khác thì không phải `brew`.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Thêm `ruby` và `bash` vào `INTERPRETERS`, vì `brew` là script của hai chương trình đó, thêm năm thư mục, viết bốn luật và bộ thử. File luật ghi chú ngắn vì sao: Homebrew không dùng `brew cleanup` (lệnh đó gỡ cả phiên bản cũ của phần mềm đã cài); Gradle không dọn cả `~/.gradle` và `java` là tên mà Gradle daemon chạy; Xcode không đụng `Archives`.
- [x] **Bước 4:** Test qua, bộ kiểm tra. Hai commit: `feat(platform): allow the caches of Cargo Git, Gradle and Xcode` và `feat: add rules for Homebrew, Cargo Git, Gradle and Xcode`.

### Task 14c: Hai luật cho Go

**Files:** Create: `rules/macos/{go-build-cache,go-module-cache}/{rule,fixture}.toml`. Modify: `crates/core/src/rule/{types,check,file}.rs`, `crates/core/src/{survey,checks}.rs`, `crates/platform/src/{tools,lib,journal}.rs`, `crates/platform/src/macos/{paths,prechecks}.rs`, `crates/platform/tests/rules.rs`, `crates/cli/src/render.rs`, `crates/cli/src/render/*.rs`, và các test đang dùng `PrecheckFailed`

**Interfaces:** Produces: `OWNER_TOOLS` có thể có nhiều mục cho một chương trình. Một luật khớp với mục có **cả** `ask` lẫn `clean` giống nó. `Precheck::NoGoFuzzInputs`, trong file luật là `no-go-fuzz-inputs`. `Hold::PrecheckFailed(Precheck)`.

| Luật | Nhóm | Hỏi | Dọn | `precheck` | `running` | `folders` trong `OWNER_TOOLS` |
|---|---|---|---|---|---|---|
| `go-build-cache` | safe | `go env GOCACHE` | `go clean -cache` | `no-go-fuzz-inputs` | `go`, `gopls`, `golangci-lint` | `{user_caches}/go-build` |
| `go-module-cache` | rebuild | `go env GOMODCACHE` | `go clean -modcache` | không có | `go`, `gopls`, `golangci-lint` | `{home}/go/pkg/mod` |

Cả hai `partial = false`, `verified = "pending"`.

| Luật | `name` | `recreated_by` | `cost` | `source` |
|---|---|---|---|---|
| `go-build-cache` | `Go build cache` | `Go fills it again as it builds and tests` | `The next build and test run take longer` | `https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching` |
| `go-module-cache` | `Go module cache` | `Go downloads modules again on the next build` | `The next build takes longer and needs a network connection. A module that is gone from its server and its proxy cannot be fetched again` | `https://go.dev/ref/mod#go-clean-modcache` |

Vì sao có `no-go-fuzz-inputs`: `go clean -cache` chỉ xoá các thư mục `00` tới `ff`, còn `fuzz` thì giữ lại (mã nguồn Go, `cmd/go/internal/clean/clean.go`). Nếu có dữ liệu trong đó thì con số "at least" sẽ cao hơn thực tế, nên mục này chỉ hiển thị. Phép kiểm tra đạt khi thư mục `fuzz` trong `GOCACHE` (biến môi trường, nếu không có thì `~/Library/Caches/go-build`) không tồn tại hoặc rỗng. Đọc lỗi thì không đạt, như mọi phép kiểm tra khác.

Biến môi trường thêm vào `QUIET`: `GOENV=off`, `GOFLAGS=` (rỗng), `GOTOOLCHAIN=local`, `GOWORK=off`. Để trống `GOFLAGS` mà không có `GOENV=off` thì Go đọc tiếp file cấu hình của người dùng, và một cờ `-modcache` hay `-fuzzcache` ở đó sẽ khiến lệnh dọn xoá nhiều hơn. `GOTOOLCHAIN=local` để Go không tải bản Go khác.

- [x] **Bước 1: Viết test:**
  - `check.rs`: hai lệnh của Go được nhận. `go env GOCACHE` đi với `go clean -modcache` bị từ chối ở `action.command.args`, và thông báo nói hai lệnh không đi với nhau. `go clean -cache -modcache`, `go clean -fuzzcache`, `go clean` bị từ chối. `no-go-fuzz-inputs` bắt buộc với build cache và bị cấm với module cache. Thông báo về chương trình lạ liệt kê mỗi tên **một** lần: `uv, npm, pip3, pnpm, go`.
  - `prechecks.rs`: đạt khi không có `fuzz`, khi `fuzz` rỗng; không đạt khi có file trong đó; theo biến `GOCACHE` khi có.
  - `tools.rs`: chương trình được hỏi và chương trình dọn đều thấy đúng bốn biến trên, kể cả khi môi trường của người dùng có `GOFLAGS=-modcache`.
  - Màn hình: mỗi `Precheck` có câu lý do riêng. Câu của uv giữ nguyên. Câu của Go: `skipped: it may hold fuzzing inputs, which Go keeps`. JSON và log vẫn ghi `precheck_failed`.
  - `rules.rs`: chương trình giả trả lời theo tham số, để hai luật của cùng một chương trình không ghi đè nhau.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. Thêm `go/pkg/mod` vào `CACHE_FOLDERS`. **Bước 4:** Test qua, bộ kiểm tra. Commit theo từng phần: `core`, `platform`, `cli`, rồi hai luật. Mỗi commit phải tự qua bộ kiểm tra.

`must_stay` ít nhất phải có: `go-build-cache`: `go/bin/x`, `go/src/x/main.go`, `go/pkg/mod/x`, `Library/Application Support/go/env`. `go-module-cache`: `go/bin/x`, `go/src/x/main.go`, `go/pkg/sumdb/x`, `Library/Caches/go-build/00/x`.

Máy này không có Go. Không cài. Chỉ dùng chương trình giả.

### Task 14d: Luật dọn nhẹ cho uv

**Files:** Create: `rules/macos/uv-cache-unused/{rule,fixture}.toml`. Modify: `crates/core/src/rule/{types,check}.rs`, `crates/core/src/survey.rs`, `crates/platform/src/tools.rs`, `crates/platform/src/macos/prechecks.rs` (chỉ chú thích), và test của chúng

**Interfaces:** Consumes: `OWNER_TOOLS` nhiều mục cho một chương trình (Task 14c).

`uv-cache-unused`: nhóm rebuild, hỏi `uv cache dir`, dọn `uv cache prune`, `partial = true`, `precheck = "uv-link-mode-not-symlink"`, `running` là `uv` và `uvx`, `verified = "pending"`. Không có `allow_git`: chỉ luật Trash cần nó.

| `name` | `recreated_by` | `cost` | `source` |
|---|---|---|---|
| `uv unused cache entries` | `uv makes the environments of tools, scripts and projects again, without packages added by hand` | `The next run of a uvx tool, script or project takes longer and may need a network connection. Packages added by hand to an environment that uv keeps in its cache are gone` | `https://docs.astral.sh/uv/concepts/cache/` |

Vì sao vẫn là REBUILD: `uv cache prune` xoá cả môi trường của `uvx`, và xoá gói mà trong cache không còn gì trỏ tới. Dự án cài bằng `link-mode = symlink` vẫn có thể đang dùng gói đó, và cấu hình trong từng dự án thì tool không thấy được.

Hai luật cùng một thư mục: hiện `survey` giữ cả hai với `Overlaps`. Ngoại lệ, và chỉ ngoại lệ này: hai luật `command` của **cùng một chương trình**, tìm thấy **đúng cùng một** đường dẫn, và **đúng một** luật là `partial`. Phần `partial` không được đo nên không có gì bị tính hai lần. Mọi trường hợp khác vẫn là `Overlaps`: khác chương trình, một bên là thư mục con, cả hai `partial`, không bên nào `partial`, hoặc một bên là luật Trash.

Chọn cả hai luật uv: kế hoạch chỉ giữ bước dọn hết, vì nó đã gồm phần kia, và in `Covers: uv unused cache entries`. Không chạy cả hai bước, vì `uv cache clean` của uv 0.13.0 trở về trước xoá luôn thư mục cache, nên bước sau sẽ bị báo nhầm là chưa làm được. `Plan::covered(&self) -> &[Covered]`, `Covered { rule: RuleId, by: RuleId }`.

- [x] **Bước 0: Siết lại phần Go,** theo lần kiểm tra Task 14c. Viết test trước, rồi một commit `fix(platform): keep the settings of a Go installation from adding flags`:
  - `GOFLAGS` trong `QUIET` đổi từ rỗng thành `-n=false`. Khi `GOFLAGS` rỗng, Go đọc tiếp `$GOROOT/go.env` dù đã có `GOENV=off` (đã thử với Go 1.27.5: `-modcache` ở đó vẫn có hiệu lực). `-n=false` là giá trị mặc định của một cờ mà mọi lệnh ở đây đều nhận, nên không đổi gì.
  - Thêm `GO_TELEMETRY_CHILD=2` vào `QUIET`: không có nó, mỗi ngày một lần `go` có thể chạy ngầm một bản sao của chính nó, bản sao đó sống lâu hơn lệnh dọn và dùng mạng. `2` nghĩa là "không làm gì" trong `golang.org/x/telemetry/start.go`. Đây là biến nội bộ, nên chú thích phải ghi nguồn.
  - Chú thích của `go_cache` nói thêm: một `GOCACHE` đặt trong `$GOROOT/go.env` cũng không được xét, và hậu quả chỉ là con số "at least" có thể cao hơn thực tế, vì `-cache` không bao giờ xoá `fuzz`.
  - `check.rs`: `is required for this tool` thành `is required for this command`, vì giờ mỗi lệnh của một chương trình có yêu cầu riêng.
- [x] **Bước 1: Viết test** trong `crates/core/tests/survey.rs`: ngoại lệ trên, và **từng** trường hợp vẫn phải bị giữ. Một test nữa: chọn cả hai luật, theo thứ tự nào, thì kế hoạch cũng chỉ có một bước, tổng dự kiến bằng đúng phần của `uv-cache`, và `covered` có một mục. Chỉ chọn luật dọn nhẹ, hoặc luật kia bị giữ lại, thì bước dọn nhẹ vẫn còn. `rules.rs` (`no_two_rules_overlap`) phải qua với cả bộ luật.
- [x] **Bước 2:** Thấy lỗi. **Bước 3:** Viết code. **Bước 4:** Test qua, bộ kiểm tra. Hai commit: `feat(core): let a partial cleaning share the folder of a full one` và `feat: add a rule for unused uv cache entries`.

### Task 15: Thử xoá thật trên máy dùng một lần

**Files:** Create: `.github/workflows/verify-rules.yml`, `scripts/check-verify.sh`, `scripts/verify/<rule-id>.sh`, và các file dùng chung `scripts/verify/{lib,projects,browsers,chromium}.sh`. Modify: `rules/macos/*/rule.toml`

**Cần người dùng:** tài khoản GitHub, và đồng ý tạo một repo để chạy workflow. (Đã đồng ý 2026-12-26: repo công khai, chưa có giấy phép trong lúc thử.) Chưa có thì dừng ở đây: mọi luật giữ `pending`, `scan` vẫn dùng được đầy đủ.

Workflow chạy trên máy ảo macOS của GitHub, máy đó bị huỷ sau mỗi lần chạy. Script trong `scripts/verify/` thoát ngay với mã 1 nếu không chạy trên máy do GitHub cung cấp (`GITHUB_ACTIONS` là `true` **và** `RUNNER_ENVIRONMENT` là `github-hosted`), để không ai chạy nhầm trên máy thật. `scripts/check-verify.sh` trong CI kiểm tra điều này.

**Kết quả:** cả 17 luật qua trong lần chạy [51954337619](https://github.com/keibuii/desilt/actions/runs/51954337619).

- [x] **Bước 1:** `gh repo create desilt --public`, rồi đẩy `main`. CI của Task 1 phải xanh.
- [x] **Bước 2:** Luật còn `pending` thì không dọn được, nên workflow tự điền `verified = "<ứng dụng> <phiên bản>, macOS <phiên bản>, <ngày>"` cho luật đang thử, chỉ trong bản sao mã nguồn trên máy ảo. Thử xong và mọi thứ đều đúng thì log in ra dòng đó để chép vào luật.
- [x] **Bước 3: Luật công cụ** (uv, npm, pip, pnpm, Cargo, Go, Gradle, Homebrew, Playwright, Xcode). Mỗi script: tạo một dự án nhỏ có một gói, chạy bản release `desilt clean --only <id> --yes --permanent`, rồi xác nhận thứ đã cài hoặc đã build **vẫn chạy**, cài hay build lại từ đầu **được**, mọi thứ nằm cạnh cache không đổi, và dung lượng trống tăng không ít hơn "at least" quá 4 MB. Riêng Playwright và Xcode chỉ chạy lại sau khi cài hoặc build lại, đúng như luật nói.
- [x] **Bước 4: Luật trình duyệt.** Chạy trong cửa sổ thật với profile mặc định, không phải chế độ headless, vì chế độ đó có thể dùng một thư mục cache khác (đã thấy `Microsoft Edge-headless`). Brave cùng hai bản Firefox Developer Edition và Nightly được cài thêm. Mỗi script: mở một trang web của chính nó để trang đó để lại cookie và dữ liệu, thêm một bookmark, đóng lại, băm toàn bộ profile trong `Application Support`, dọn, so lại mã băm, rồi mở lại và xem trang web còn thấy đủ những gì đã để lại không.
- [x] **Bước 5:** Với mỗi luật, mở ứng dụng hoặc chạy công cụ rồi chạy `scan`: mục đó phải bị giữ với lý do `AppRunning`. Gõ sai tên trong `running` thì chỉ bước này phát hiện được.
- [x] **Bước 6:** Thử cả đường Trash: `clean --only cargo-registry --yes` không có `--permanent`, các mục phải nằm trong `~/.Trash` của máy ảo, đặt lại được và vẫn dùng được. Chỉ luật này được thử qua đường Trash, vì mọi luật dùng chung một đoạn code. Các luật khác được thử với `--permanent`.
- [x] **Bước 7:** Mỗi luật một commit `rule(<id>): record verification`, trên nhánh `verify/tools`. Nhánh này được gộp vào `main` với từng commit giữ nguyên, không squash, để khoá lại một luật chỉ cần một lần `git revert`.

**Thêm khi thử `pnpm-store`:** `Precheck::Pnpm12_23OrLater`, trong file luật là `pnpm-12.23-or-later`, bắt buộc với `pnpm` trong `OWNER_TOOLS`. Theo changelog của pnpm, trước 12.23.0 `pnpm store prune` còn xoá cả thứ mà dự án đang dùng, nên không được chạy các bản đó. Phép kiểm tra hỏi `pnpm --version` trong sandbox như mọi câu hỏi khác. Không trả lời, trả lời không phải phiên bản, hay bản có hậu tố như `12.23.0-rc.1` đều không đạt. Câu in ra: `skipped: it needs pnpm 12.23 or later, which could not be confirmed`. Script thử cả hai phía: 12.22.0 bị giữ, 12.23.0 dọn xong mọi thứ vẫn chạy. Dự án dùng global virtual store mà đã bị chuyển chỗ sau lần `pnpm install` gần nhất, hoặc nằm trên ổ đĩa không được nối trong lúc dọn, thì không chạy nữa cho tới khi `pnpm install` lại. Vì vậy luật chuyển từ `safe` sang `rebuild`, và `cost` nói điều này trước tiên.

Giới hạn: không có tài khoản nào đăng nhập vào chính trình duyệt, và không có extension do người dùng cài. Đăng nhập được thử bằng cookie của trang web tự làm, không phải bằng tài khoản ở một trang thật.

---

# Giai đoạn 3: phát hành (nhánh `docs/release`)

### Task 16: So với Mole, README và hướng dẫn viết luật

**Files:** Create: `scripts/benchmark.sh`, `README.md`, `README.vi.md`, `CONTRIBUTING.md`, `CHANGELOG.md`

- [ ] **Bước 1:** `benchmark.sh` chạy trên máy ảo GitHub Actions, không chạy trên máy người dùng. Tạo sẵn cache khoảng 300.000 file, rồi đo ba lần liên tiếp: `desilt scan`, `mo clean --dry-run`, và `du -sk` trên cùng các thư mục. In phiên bản, thời gian trung vị, RAM tối đa.
- [ ] **Bước 2:** Ghi rõ trong README hai tool không quét cùng phạm vi: Mole có nhiều luật hơn. **Chỉ viết "nhanh hơn" nếu số đo cho thấy vậy**, kèm máy và phiên bản. Chậm hơn thì cũng ghi.
- [x] **Bước 3:** README gồm: ví dụ màn hình lấy từ bản dùng thử (`scripts/demo.sh scan`), cách cài từ mã nguồn, bảng luật, "at least" nghĩa là gì, và câu nói rõ không tool nào an toàn tuyệt đối nên hãy có bản sao lưu. `README.vi.md` cùng nội dung.
- [ ] **Bước 4:** `CONTRIBUTING.md`: thêm một luật từng bước, ý nghĩa của `source` và `verified`, checklist vùng nhạy cảm. Bộ kiểm tra. Commit `docs: add readme, contributing guide and benchmark`.

### Task 17: Phát hành v0.1.0

**Cần người dùng chốt trước:** đồng ý phát hành, và giấy phép.

- [x] **Bước 1:** Rà lịch sử trước khi công khai: `git log -p` không chứa tên người dùng, email ngoài phần tác giả, đường dẫn thật, hay link phiên AI. Báo kết quả cho người dùng.
- [ ] **Bước 2:** Thêm `LICENSE` và trường `license` trong `Cargo.toml`, bỏ `publish = false`, sửa mục giấy phép trong hai README. Chờ CI xanh. Bật bảo vệ nhánh `main`, theo mục Merge của `git-workflow.md`.
- [ ] **Bước 3:** Tag `v0.1.0`, tạo release có mục "What is now removed". Tạo repo `homebrew-tap` với formula build từ mã nguồn.
- [ ] **Bước 4:** Kiểm tra cài đặt từ đầu trên máy ảo GitHub Actions bằng cả hai cách: `brew install <tài khoản>/tap/desilt` và `cargo install --git <repo> desilt`. Mỗi cách chạy `scan` thành công.

---

## Ngoài kế hoạch này

- **Snapshot Time Machine chưa thử tự động được**, vì tạo snapshot trên ổ ảo cần quyền hệ thống. Code giấu "likely" khi có snapshot và có test đơn vị cho việc đó. Cần thử tay trên một máy có dùng Time Machine.
- Windows, quét lại nhanh, Docker, giao diện đồ hoạ: xem mục 8 của bản thiết kế.
- Thư mục build trong các dự án: có [kế hoạch riêng](2026-12-27-project-folders-plan.md).
