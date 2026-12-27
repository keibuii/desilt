# Project Folders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `desilt scan --projects <thư mục>` và `desilt clean --projects <thư mục>` tìm `node_modules`, `target`, `.venv`, `.next` trong nơi người dùng chỉ định, và chỉ dọn cái nào có đủ bằng chứng là tạo lại được.

**Architecture:** Một luồng riêng cạnh luồng cache, dùng chung chốt chặn, cách đo, `Plan`, `clean::execute` và nhật ký. Luật dự án là kiểu dữ liệu riêng (`ProjectRule`), vì chúng không có vị trí cố định và mỗi cách tạo lại có `verified` riêng. `platform` chỉ đi tìm và đọc tên file; `core` xét bằng chứng. Xoá cả thư mục cần một `Proof` mà chỉ phần xét bằng chứng tạo ra được.

**Tech Stack:** như hiện nay, không thêm thư viện nào.

**Spec:** [thiết kế](2026-12-26-project-folders-design.md). Cũng ràng buộc: [kiến trúc](architecture.md), [luồng gọi hàm](call-flow.md), [quy ước code](code-conventions.md), [quy trình Git](git-workflow.md).

## Global Constraints

- **KHÔNG XOÁ GÌ TRÊN MÁY CỦA NGƯỜI DÙNG.** Mọi điều cấm trong `CLAUDE.md` giữ nguyên. Thêm cho phần này: không chạy `cargo clean`, `mvn clean`, `sbt clean`, `npm ci`, `git clean` trong thư mục nào không phải do chính task tạo ra trong scratchpad; không chạy script nào trong `scripts/verify/` trên máy này; không chạy `desilt` với `--projects` trỏ vào thư mục thật của người dùng, trừ khi người điều phối nói rõ.
- Không chọn sẵn mục nào. `--yes` không có `--only` thì không dọn gì.
- Thiếu một bằng chứng, đọc không được, hoặc thấy điều lạ: giữ lại, kèm lý do.
- Không chạy code của dự án. Chương trình duy nhất được gọi là `git`, trong sandbox đang có, với đúng các câu lệnh ở mục 4.3 của thiết kế.
- `scan` và `--dry-run` chỉ nhận `ReadPorts`. `clean::execute` vẫn là hàm duy nhất dẫn tới việc xoá.
- Hàm tối đa 40 dòng, 4 tham số, 2 cấp lồng. `struct` tối đa 8 trường. `trait` tối đa 5 hàm. File tối đa 400 dòng code.
- Không `unwrap`, `expect`, `panic!` ngoài test. `unsafe` chỉ trong `crates/platform/src/macos/`. Xoá và chuyển file chỉ trong `remover.rs`, chạy chương trình chỉ trong `tools.rs`.
- Test không đọc hay ghi home thật, và chỉ xoá thứ nó vừa tạo. Test làm phiền hệ thống thì `#[ignore = "...; CI runs it"]`.
- Tiếng Anh: code, comment, commit, chữ trên màn hình, luật. Tiếng Việt: `docs/`, `README.vi.md`.
- Luật mới bắt đầu bằng `verified = "pending"`. Chỉ lần thử xoá thật trên máy GitHub mới đổi được.
- Không có gì về máy của người dùng trong repo: tên, đường dẫn, số đo.
- **Bộ kiểm tra** trước mỗi commit: `cargo fmt --all --check`, `scripts/check-size.sh`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses sources advisories`. Luôn đặt `CARGO_CACHE_AUTO_CLEAN_FREQUENCY=never`.

**Nhánh:** `feat/project-folders`, tách từ `main`. Mỗi task một hoặc vài commit, mỗi commit tự build và qua test.

## Review Focus

1. `--projects .`, đường dẫn tương đối, có `/` ở cuối, viết khác hoa thường, hoặc đi qua symlink tới một nơi trong home: hiểu là thư mục thật ở đó, và xét chốt chặn trên đường dẫn thật. → Task 6
2. Thư mục tên có dấu cách, `*`, `[`, `:` hoặc dấu xuống dòng: Git được hỏi đúng thư mục đó, và tên in ra không điều khiển được terminal. → Task 3, Task 7
3. Hai `--projects` lồng nhau hoặc trùng nhau: mỗi thư mục chỉ hiện và chỉ dọn một lần. → Task 5
4. `--projects` trỏ vào chính một `node_modules` hoặc vào bên trong nó: từ chối với mã 2, không đề nghị gì. → Task 5, Task 7
5. Worktree và submodule (`.git` là file), và repo Git đặt ở chính home: hỏi đúng repo gần nhất, không đoán. → Task 3

## Cấu trúc file

```
rules/projects/<id>/{rule.toml,fixture.toml}    sáu luật
crates/core/build.rs                            đóng gói thêm rules/projects
crates/core/src/rule/project.rs                 ProjectRule, FolderSigns, Sign, Recipe
crates/core/src/rule/project_file.rs            đọc TOML thành ProjectRule
crates/core/src/evidence.rs                     xét bằng chứng, Proof
crates/core/src/projects.rs                     use case: tìm và xét thư mục build
crates/core/src/{guard,plan,clean,ports,survey}.rs   mở rộng
crates/core/src/clean/build_folder.rs           kiểm tra lại và xoá một thư mục build
crates/platform/src/macos/crawl.rs              hàng đợi song song, chuyển từ meter.rs
crates/platform/src/macos/projects.rs           đi tìm, liệt kê tên
crates/platform/src/macos/git.rs                hỏi Git
crates/platform/src/{tools,remover,lib}.rs, macos/{apps,process,bulk,meter,paths}.rs   mở rộng
crates/cli/src/commands/projects.rs             scan và clean với --projects
crates/cli/src/render/projects.rs               dòng của danh sách, kế hoạch, JSON
crates/cli/tests/projects.rs                    chạy cả lệnh trên home giả
scripts/verify/<id>.sh, .github/workflows/verify-projects.yml
```

---

### Task 1: Luật dự án là dữ liệu

**Files:** Create `crates/core/src/rule/{project,project_file}.rs`, `rules/projects/cargo-target/{rule.toml,fixture.toml}`. Modify `crates/core/build.rs`, `crates/core/src/rule.rs`.

**Interfaces — Produces** (`desilt_core::rule`):

```rust
pub struct ProjectRule {
    pub id: RuleId,
    pub folder: FolderSigns,
    /// Programs that must not be working in the project.
    pub running: Vec<String>,
    pub text: ProjectText,
    /// The ways to make the folder again, at least one.
    pub again: Vec<Recipe>,
}
pub struct ProjectText { pub name: String, pub made_by: String, pub recreated_by: String, pub cost: String }
pub struct FolderSigns {
    pub names: Vec<String>,
    /// Of each group, one has to be beside the folder.
    pub beside: Vec<Vec<Sign>>,
    /// One of these has to be directly inside. Empty when the name is enough.
    pub marks: Vec<Sign>,
    /// What the tool makes at the top. `None` when anything may be there.
    pub known: Option<Known>,
}
pub struct Known {
    pub entries: Vec<Sign>,
    /// A folder that directly holds one of these is known too, whatever its name.
    pub folders_with: Vec<Sign>,
}
pub struct Sign { pub within: Option<String>, pub pattern: String, pub kind: SignKind }
pub enum SignKind { File, Folder }
pub struct Recipe {
    /// What the user runs to get the folder back, such as `npm ci`.
    pub command: String,
    /// The file beside the folder that says what to install. `None` when the project's own files do.
    pub file: Option<String>,
    /// Has to be directly inside as well, where one file name serves two tools.
    pub mark: Option<String>,
    pub evidence: Evidence,
}
pub fn parse_project(folder: &str, toml: &str) -> Result<ProjectRule, RuleError>;
pub fn embedded_projects() -> Vec<ProjectRule>;   // sorted by id
pub fn find_project<'r>(rules: &'r [ProjectRule], id: &str) -> Option<&'r ProjectRule>;
```

**Dạng file.** Một `Sign` viết là một chuỗi: `Cargo.toml` là file, `app/` là thư mục, `*` như trong `location.paths` hiện nay, và `project/build.properties` là file ở cạnh khi thư mục cha tên là `project` (chỉ dùng được trong `beside`).

```toml
id = "cargo-target"

[folder]
names = ["target"]
beside = [["Cargo.toml"]]
marks = ["CACHEDIR.TAG", ".rustc_info.json"]
known = [
    "CACHEDIR.TAG", ".rustc_info.json", ".rustdoc_fingerprint.json", ".future-incompat-report.json",
    "debug/", "release/", "doc/", "package/", "tmp/", "cargo-timings/",
]
known_folders_with = [".cargo-lock", "CACHEDIR.TAG"]

[safety]
running = ["cargo", "rustc", "rust-analyzer"]

[text]
name = "Cargo build folder"
made_by = "Cargo"
recreated_by = "Cargo builds it again"
cost = "The next build takes much longer. Programs you built are in it too, such as target/release/<name>"

[[again]]
command = "cargo build"
source = "https://doc.rust-lang.org/cargo/commands/cargo-clean.html"
verified = "pending"
```

- [ ] **Bước 1: Test đọc luật.** Trong `project_file.rs`: `reads_every_field`; `refuses_an_unknown_field`; `refuses_a_rule_without_a_way_to_make_it_again`; `refuses_an_empty_list_of_names`; `refuses_a_name_with_a_slash_or_a_star` (chỉ `names`); `refuses_a_parent_outside_of_beside` (`project/x` trong `marks`); `refuses_known_folders_with_without_known`; `refuses_two_recipes_for_the_same_file_and_mark`; `refuses_a_source_that_is_no_https_address`. Kiểu viết theo `rule/file.rs` (`samples`, `assert_refused`).
- [ ] **Bước 2: Chạy, thấy thất bại.** `cargo test -p desilt-core project_file`
- [ ] **Bước 3: Viết hai file.** Dùng lại `check_identity` (tách phần `os` ra, vì luật dự án không có trường đó), `check_source`, `read_verified`, `require_text`, `require_entries` của `check.rs`. Hai file mới cũng được `build.rs` biên dịch, nên chỉ dùng nhau qua `super`.
- [ ] **Bước 4: Đóng gói.** `build.rs` ghi thêm bảng `PROJECT_TEXTS` từ `rules/projects/*`, với cùng cách báo lỗi. Hai thư mục không được có id trùng nhau: build thất bại, và `embedded_projects` có test `no_project_rule_shares_an_id_with_a_cache_rule`.
- [ ] **Bước 5: Bộ kiểm tra, rồi commit** `feat(core): read rules for build folders in projects`

### Task 2: Đi tìm, và đọc tên ở cạnh, ở trong

**Files:** Create `crates/core/src/evidence.rs`, `crates/platform/src/macos/{crawl,projects}.rs`. Modify `crates/core/src/ports.rs`, `crates/platform/src/{lib.rs,macos/meter.rs,macos/mod.rs}`, `crates/core/tests/support/mod.rs`.

**Interfaces — Consumes:** `FolderSigns`, `Sign` (Task 1). **Produces:**

```rust
// ports.rs
pub struct Named { pub name: OsString, pub kind: NamedKind }
/// `Other` is a link, a socket or anything else that is neither.
pub enum NamedKind { File, Folder, Other }
pub struct FoundFolders {
    pub folders: Vec<PathBuf>,          // sorted
    /// How many folders on the way could not be looked into.
    pub unreadable: u64,
}
pub trait ProjectFinder {
    /// Every folder below `root` that one of `signs` is about, none inside another.
    fn find(&self, root: &Path, signs: &[FolderSigns]) -> Result<FoundFolders, PortError>;
    /// What is directly in `dir`. Fails when `dir` is a link or no folder.
    fn entries(&self, dir: &Path) -> Result<Vec<Named>, PortError>;
}
// ReadPorts gains `pub projects: &'a dyn ProjectFinder`

// evidence.rs
/// Whether `signs` are about a folder called `name` in `parent`, which holds `beside`.
pub fn is_candidate(signs: &FolderSigns, name: &OsStr, parent: &Path, beside: &[Named]) -> bool;
```

- [ ] **Bước 1: Test cho `is_candidate`** (thuần, không ổ đĩa): tên đúng nhưng thiếu file ở cạnh → `false`; mỗi nhóm trong `beside` đều phải có; `package.json` là symlink hoặc là thư mục → `false`; `app/` là file → `false`; `project/build.properties` chỉ tính khi thư mục cha tên `project`; so tên phân biệt hoa thường.
- [ ] **Bước 2: Viết `is_candidate`,** so tên bằng `rule::level_matches`.
- [ ] **Bước 3: Chuyển `crawl`, `Queue`, `State`, `Job` sang `macos/crawl.rs`,** không đổi hành vi. Commit riêng: `refactor(platform): move the parallel walk to a file of its own`
- [ ] **Bước 4: Test cho `find`** trong thư mục tạm: thấy `a/target` cạnh `Cargo.toml`; không thấy `target` không có gì ở cạnh, nhưng vẫn đi vào trong nó và thấy dự án nằm ở đó; không đi vào thư mục đã nhận ra (`node_modules/x/node_modules` không hiện); không vào `.git`; không theo symlink, dù nó tên `node_modules`; thư mục không đọc được thì đếm vào `unreadable` và vẫn tìm tiếp; tên có dấu, dấu cách, xuống dòng vẫn tìm thấy; `root` không có → `PortError::NotFound`. Test `stays_on_the_volume` tạo ổ ảo thì gắn `#[ignore]` như các test cùng loại.
- [ ] **Bước 5: Viết `macos/projects.rs`** với `pub struct MacProjects { pub threads: usize }`. Mỗi thư mục liệt kê một lần bằng `fs::read_dir` và `file_type`, so `dev` với thư mục gốc trước khi đọc. Không đọc nội dung file nào.
- [ ] **Bước 6: Nối vào `MacPlatform::read_ports`,** thêm vào `Fakes` của `core` (gọi chưa chuẩn bị trước thì panic, như các cổng khác). Bộ kiểm tra, commit `feat(platform): find build folders below a folder`

### Task 3: Hỏi Git, và ai đang làm việc trong dự án

**Files:** Create `crates/platform/src/macos/git.rs`. Modify `crates/core/src/ports.rs`, `crates/platform/src/tools.rs`, `crates/platform/src/macos/{apps,process,mod}.rs`, `crates/platform/src/lib.rs`, các bản giả của `RunningApps`.

**Interfaces — Produces:**

```rust
pub trait Git {
    /// The nearest folder around `folder` that holds a `.git`, whatever kind that is.
    fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError>;
    /// Whether Git sees a file in any of `folders`, which lie in `repository`: a committed one,
    /// or one that it does not ignore.
    fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError>;
}
// RunningApps gains:
    /// Whether a program with one of these names has its current folder in `project`.
    fn any_working_in(&self, names: &[String], project: &Path) -> Result<bool, PortError>;
// ReadPorts gains `pub git: &'a dyn Git`
```

- [ ] **Bước 1: Test với `git` thật** trong repo tạm, mỗi ca một test: bị bỏ qua hoàn toàn → `false`; không bị bỏ qua → `true`; một file đã commit bằng `add -f` trong thư mục bị bỏ qua → `true`; `.gitignore` nằm bên trong môi trường (như `venv` của Python 3.13) → `false`; thư mục rỗng → `false`; tên có dấu cách, `*`, `[a]`, `:(top)`, xuống dòng → hỏi đúng thư mục đó, và một thư mục khác khớp mẫu không ảnh hưởng; hai thư mục, một bị thấy → `true`; đã commit hơn 64 KiB tên file → `true` chứ không phải lỗi; `.git` là file (worktree và submodule) → `repository_of` trả về đúng thư mục đó; repo ở home giả, dự án không có repo riêng → trả về home giả; `GIT_DIR`, `GIT_INDEX_FILE` trong môi trường trỏ đi nơi khác → không ảnh hưởng.
- [ ] **Bước 2: Test không chạy chương trình của repo lạ.** Repo có `core.fsmonitor` trỏ tới một script `sleep 30`: câu trả lời đến trong 5 giây. Ghi trong báo cáo rằng bỏ `-c core.fsmonitor=false` thì test này thất bại.
- [ ] **Bước 3: Viết phần gọi Git.** Các câu lệnh đúng như mục 4.3 của thiết kế, thêm `-C <repository>`, chạy trong sandbox `PROFILE` đang có, giới hạn 10 giây, bỏ mọi biến môi trường bắt đầu bằng `GIT_`, đặt `GIT_OPTIONAL_LOCKS=0`. Với câu 2, có chữ in ra thì là `true`, dù chương trình thoát thế nào; không in gì mà mã thoát khác 0 thì là lỗi. Danh sách của câu 3 phải đọc được trọn vẹn, không thì là lỗi. `/usr/bin/git` thêm vào `FORWARDERS`. `tools.rs` đang có 385 dòng code: phần riêng của Git nằm trong `git.rs`, `tools.rs` chỉ thêm một hàm chung (chạy một câu hỏi, cho biết có in gì không).
- [ ] **Bước 4: Test cho `any_working_in`** với bảng tiến trình giả và một tiến trình thật do test tạo: có tên và thư mục hiện hành nằm trong dự án → `true`; đúng tên ở dự án khác → `false`; `zsh` ở trong dự án → `false`; `python` khớp `python3.13` và `Python`; không đọc được thư mục hiện hành của tiến trình cùng người dùng → lỗi; tiến trình đã kết thúc hoặc của người khác → bỏ qua; chính desilt → bỏ qua.
- [ ] **Bước 5: Viết `process::current_folder(pid) -> io::Result<PathBuf>`** bằng `PROC_PIDVNODEPATHINFO` và `any_working_in`. Tên khớp như `is_called` hiện nay, cộng với đuôi là số phiên bản. Không đổi cách khớp của hai hàm đang có.
- [ ] **Bước 6: Bộ kiểm tra, hai commit:** `feat(platform): ask Git whether it sees a folder`, `feat(platform): see which programs work in a project`

### Task 4: Lần sửa gần nhất

**Files:** Modify `crates/platform/src/macos/{bulk,meter}.rs`, `crates/core/src/ports.rs`.

**Interfaces — Produces:** `Measurement` thêm `pub last_changed: Option<SystemTime>`: lần sửa mới nhất của file và thư mục ở trong, kể cả chính nó. Tính cả thư mục, vì pnpm và uv chép file kèm thời gian cũ từ kho, nên chỉ thư mục mới cho biết lần cài.

- [ ] **Bước 1: Test:** ba file có thời gian đặt trước và một thư mục mới hơn → lấy cái mới nhất; file trong thư mục con sâu vẫn tính; thời gian ở tương lai trả về nguyên như đã đọc.
- [ ] **Bước 2: Xin thêm `ATTR_CMN_MODTIME`** trong `getattrlistbulk`, đọc đúng thứ tự bit của `man 2 getattrlist`, kiểm tra độ dài trước khi đọc.
- [ ] **Bước 3: Đo.** Một cây khoảng 100.000 file trong scratchpad, trước và sau, mỗi bên 10 lần xen kẽ, bản release. Chậm hơn quá 3% thì báo lại thay vì commit.
- [ ] **Bước 4: Bộ kiểm tra, commit** `feat(platform): tell when a folder last changed`

### Task 5: Xét bằng chứng

**Files:** Create `crates/core/src/projects.rs`, `crates/core/tests/projects.rs`. Modify `crates/core/src/{evidence,guard,survey,lib}.rs`, mọi chỗ tạo `Policy`.

**Interfaces — Consumes:** Task 1 đến 4. **Produces:**

```rust
// guard.rs
// Policy gains: /// Where the user wants build folders looked for. Only `approve_build_folder` reads them.
//               pub project_roots: Vec<PathBuf>,
// Refusal gains: OutsideProjects
pub fn check_project_root(facts: &PathFacts, policy: &Policy) -> Result<(), Refusal>;
pub fn approve_build_folder(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal>;

// survey.rs, Hold gains:
NoMark, Foreign(String), NoRecord, SeenByGit, GitUnknown(PortError), ProjectInUse,

// evidence.rs
pub(crate) struct Judged<'r> { pub rule: &'r ProjectRule, pub recipe: Option<&'r Recipe>, pub hold: Option<Hold> }
/// `None` when no rule is about the folder.
pub(crate) fn judge<'r>(rules: &'r [ProjectRule], folder: &Path, read: &ReadPorts<'_>) -> Option<Judged<'r>>;

// projects.rs
pub struct BuildFolder {
    pub rule: ProjectRule,
    pub path: PathBuf,
    /// `None` when the guard refused it, or it could not be measured.
    pub target: Option<Target>,
    pub recipe: Option<Recipe>,
    pub repository: Option<PathBuf>,
    pub last_changed: Option<SystemTime>,
    pub hold: Option<Hold>,
}
pub struct ProjectSurvey { pub folders: Vec<BuildFolder>, pub unreadable: u64 }   // most `at_least` first, then by path
pub enum RootProblem { Unreadable(PortError), InBuildFolder }
pub fn survey(rules: &[ProjectRule], policy: &Policy, read: &ReadPorts<'_>) -> Result<ProjectSurvey, (PathBuf, RootProblem)>;
```

**Thứ tự xét,** lý do đầu tiên được báo: chốt chặn từ chối → không đọc được → `NoMark` → `Foreign` → `NoRecord` → `OtherRecord` → `SeveralRecords` → `NotVerified` → `GitUnknown` → `SeveralRecords` hoặc không đọc được, xét theo các thư mục phía trên → `SeenByGit` → `InUse`, `ProjectInUse` → bên trong có repo Git khác hoặc phần không đọc được. Bước sau chỉ hỏi cho thư mục đã qua bước trước, nhưng mọi thư mục được chốt chặn duyệt đều được đo để hiện dung lượng.

- **Nhiều luật cùng khớp** (`Cargo.toml` và `pom.xml` cạnh cùng một `target`): lấy luật đầu tiên có dấu ở trong, không có thì luật đầu tiên. Mục lạ của công cụ kia sẽ giữ nó lại.
- **Mục lạ:** `.DS_Store` luôn được bỏ qua. Có nhiều thì nói tên đứng đầu theo thứ tự chữ cái. `known_folders_with` chỉ liệt kê những thư mục chưa nhận ra tên.
- **Cách tạo lại:** `Recipe` hợp khi có `file` ở cạnh (là file thường) và `mark` ở trong. Trong các cách hợp, lấy cách đã thử trước; không có thì `NotVerified`. Có `file` mà thiếu `mark` ở mọi cách: `OtherRecord`. Nhiều cách có `file` ở cạnh, có lệnh khác nhau và đều có thể đã tạo ra thư mục (`mark` ở trong; có một cách không có `mark` thì tính mọi cách), kể cả cách chưa thử: `SeveralRecords`. Trong repo Git, `file` của một cách có lệnh khác nằm ở thư mục phía trên dự án, tới gốc của repo, cũng là `SeveralRecords`. Cách không có `mark` thì không hợp khi bên trong có `mark` của một cách khác trong cùng luật. Không có `file` nào: `NoRecord`.
- **Git:** mỗi repo hỏi một lần cho mọi thư mục còn lại. Trả lời `false` thì tất cả qua. Trả lời `true` hoặc lỗi thì hỏi lại từng thư mục, để chỉ giữ đúng cái có vấn đề.
- **Dự án** để hỏi `any_working_in` là `repository`, không có thì là thư mục cha.
- **Thư mục gốc:** bỏ cái trùng và cái nằm trong cái khác. Nếu chính nó, hoặc một thư mục quanh nó bên dưới home, là thư mục build theo `is_candidate` thì là `InBuildFolder`.

- [ ] **Bước 1: Test cho chốt chặn.** `check_project_root`: chính home, ngoài home, trong hoặc quanh một thư mục được bảo vệ (`~/Library`), qua symlink, ổ khác, người khác sở hữu: đều bị từ chối. `approve_build_folder`: ở ngoài mọi `project_roots`, và chính `project_root` → `OutsideProjects`; thư mục cache → `OutsideProjects`; `project_roots` rỗng → từ chối mọi thứ. `approve` không chấp nhận thư mục chỉ nằm trong `project_roots`. Mở rộng property test đang có.
- [ ] **Bước 2: Test cho `judge` và `survey` bằng cổng giả.** Một test bảng `one_missing_piece_is_enough_to_hold`: bắt đầu từ một dự án đủ mọi thứ (không bị giữ), bỏ đi đúng một bằng chứng mỗi lần, và so lý do. Thêm một test cho mỗi gạch đầu dòng ở trên, cho thứ tự lý do, và cho việc **không hỏi** Git hay tiến trình khi bước trước đã giữ.
- [ ] **Bước 3: Viết phần còn thiếu.** `match` trên `Hold` và `Refusal` ở `platform/journal.rs` và `cli/render` phải đủ nhánh; câu chữ ở Task 7, tên trong JSON và nhật ký: `no_mark`, `foreign_entry`, `no_record`, `seen_by_git`, `git_unknown`, `project_in_use`.
- [ ] **Bước 4: Bộ kiểm tra, hai commit:** `feat(core): let the guard approve folders in named projects`, `feat(core): hold a build folder unless all evidence is there`

### Task 6: Lập kế hoạch và xoá cả thư mục

**Files:** Create `crates/core/src/clean/build_folder.rs`. Modify `crates/core/src/{plan,clean,evidence,guard,ports}.rs`, `crates/platform/src/{remover,journal,lib}.rs`, `crates/platform/src/macos/paths.rs`, chỗ dùng `step.rule`.

**Interfaces — Consumes:** Task 5. **Produces:**

```rust
// plan.rs
pub enum Subject { Cache(Rule), Build(ProjectRule) }
// Step: `rule: Rule` becomes `subject: Subject`; pub fn rule_id(&self) -> &RuleId
/// One step for each folder. A held one is left out.
pub fn build_for_projects(chosen: &[&BuildFolder], removal: Removal) -> Plan;

// evidence.rs. Private fields; only `prove` makes one.
pub struct Proof { folder: PathBuf }
pub(crate) fn prove(rule: &ProjectRule, folder: &Path, read: &ReadPorts<'_>) -> Result<Proof, Hold>;

// guard.rs. Not Clone, made only here.
pub struct ClearedFolder { path: PathBuf, identity: FileIdentity }
pub fn clear_build_folder(approved: &ApprovedPath, fresh: PathFacts, proof: Proof, policy: &Policy) -> Result<ClearedFolder, Refusal>;

// ports.rs, Remover gains:
fn trash_folder(&self, target: ClearedFolder) -> Result<(), PortError>;   // the folder itself, as one item
fn delete_folder(&self, target: ClearedFolder) -> Result<(), PortError>;

// platform
pub enum RootError { Unreadable(PathBuf, PortError), Refused(PathBuf, Refusal) }
impl MacPlatform {
    /// The policy with these folders as project roots, each as the disk spells it.
    pub fn policy_with_projects(&self, typed: &[PathBuf]) -> Result<Policy, RootError>;
    /// Like `open_writers`, for the roots that such a policy has.
    pub fn open_project_writers(&self, roots: &[PathBuf]) -> Result<Writers, PortError>;
}
```

**Thứ tự ngay trước khi xoá một thư mục build:** đo lại (repo Git khác hoặc phần không đọc được ở trong) → `any_running_from`, `any_working_in` → `prove` (tên, file ở cạnh, dấu, mục lạ, lockfile, `verified`, Git) → `journal.started` → `paths.facts` → `clear_build_folder` → xoá → `journal.finished`. Khác lúc quét ở bất kỳ đâu thì `Skipped`.

- [ ] **Bước 1: Test biên dịch** cho `Proof`, `ClearedFolder` theo kiểu `compile_fail` của `ClearedPath`: không tự viết ra được, không dùng hai lần, và `trash_contents` không nhận `ClearedFolder`, `trash_folder` không nhận `ClearedPath`.
- [ ] **Bước 2: Test cho `build_for_projects` và `execute`** bằng cổng giả: chỉ thư mục được chọn có bước, dù cùng luật với thư mục khác; mục bị giữ thì không; `expected` gộp `Usage` trước khi tính; so đúng thứ tự lời gọi ở trên; mỗi bằng chứng mất đi sau khi quét → `Skipped` với đúng lý do và không có lời gọi xoá; `Proof` của thư mục khác → `ChangedSinceScan`; không ghi được nhật ký → không xoá.
- [ ] **Bước 3: Viết phần `core`.** Với một bước `Build`, `Operation::Delete` gọi `delete_folder`, còn lại gọi `trash_folder`: nhầm thì nhầm về phía lấy lại được.
- [ ] **Bước 4: Test cho `remover`** trong thư mục tạm: `delete_folder` xoá cả thư mục và không đụng gì ở cạnh; symlink ở trong bị xoá mà đích còn nguyên; thư mục bị thay sau khi kiểm tra → không xoá gì; bản debug không đưa gì vào Trash của ổ chứa home. Test Trash thật (thành **một** mục) chạy trên ổ ảo, `#[ignore]`.
- [ ] **Bước 5: Viết `trash_folder`, `delete_folder`** bằng `remove_entry` và `leads_to_cleared` đang có.
- [ ] **Bước 6: Test cho `policy_with_projects`** (Review Focus 1): tương đối, `.`, `/` ở cuối, khác hoa thường, symlink tới nơi khác trong home → đường dẫn thật; symlink tới `Documents` → `Protected`; không tồn tại, hoặc là file → `Unreadable`.
- [ ] **Bước 7: Bộ kiểm tra, commit** theo từng ý: `feat(core): plan and remove single build folders`, `feat(platform): remove a whole build folder`

### Task 7: `scan --projects` và `explain`

**Files:** Create `crates/cli/src/commands/projects.rs`, `crates/cli/src/render/projects.rs`, `crates/cli/tests/projects.rs`. Modify `crates/cli/src/{args,lib,main,render}.rs`, `commands/{scan,explain,mod}.rs`, `render/{explain,document}.rs`, `tests/common/mod.rs`, `examples/demo.rs` (chỉ để biên dịch).

**Interfaces — Produces:** `App` thêm `pub project_rules: Vec<ProjectRule>`. `ScanArgs` và `CleanArgs` thêm:

```rust
/// Look for build folders below this folder instead of caches. Can be given more than once
#[arg(long, value_name = "FOLDER")]
pub projects: Vec<PathBuf>,
```

`--personal` không đi cùng `--projects` (`conflicts_with`).

**Màn hình,** như mục 3 của thiết kế:

- Dòng đầu, cho người đọc: `Looking for build folders, which can take a while...`. Với `--json` thì không có.
- Tiêu đề `IN YOUR PROJECTS`, `at least`, `last changed`. Dấu luôn là `[ ]`. Một `--projects` thì đường dẫn viết từ thư mục đó, nhiều thì viết từ `~`.
- `last changed`: dưới 24 giờ hoặc ở tương lai `today`; dưới 48 giờ `yesterday`; dưới 60 ngày `N days ago`; dưới 730 ngày `N months ago` (30 ngày); còn lại `N years ago`. Hàm nhận `now` làm tham số.
- Ghi chú: lý do bị giữ thay cho `last changed`; `du says ...` và `likely ...` như hiện nay; `not in Git` khi không có repo.
- `node_modules` bị giữ vì `NoRecord` và nằm dưới dự án của một `node_modules` khác được gom thành một dòng cuối: `  [ ] 12 more node_modules   340 MB   skipped: nothing beside them says which packages to install again`. Câu này không nói chúng thuộc về dự án ở trên, vì một `node_modules` để quên ở thư mục cha không chứng tỏ điều đó.
- Dòng cuối: `Nothing is selected for you.     Next: desilt clean --projects ~/code`. Không có mục nào chọn được thì bỏ phần `Next`. Không thấy gì: `No build folders that desilt knows were found there.` `unreadable` lớn hơn 0: `N folders could not be looked into.`

| `Hold` | Câu |
|---|---|
| `NoMark` | `skipped: nothing in it shows that Cargo made it` |
| `Foreign` | ``skipped: it also holds `samples`, which desilt does not know as something Cargo makes`` |
| `NoRecord` | `skipped: nothing here says which packages to install again` |
| `OtherRecord` | `skipped: nothing in it shows that the tool of the lockfile beside it installed it` |
| `SeveralRecords` | `skipped: the files beside it or in a folder above are of more than one tool, and any of these could have installed it` |
| `SeenByGit` | `skipped: Git does not ignore everything in it` |
| `GitUnknown` | `skipped: Git could not say whether it ignores this: <lý do>` |
| `ProjectInUse` | `skipped while cargo or rustc is working in this project` |

**JSON:** `{"has_snapshots", "projects": [{"id", "path", "at_least", "likely", "unmeasured", "unreadable", "last_changed" (giây Unix), "in_git", "make_again", "hold": {"reason", "message"}}], "unreadable_folders"}`. Mọi thư mục đều có mặt, không gom.

**Lỗi tham số, mã 2:** thư mục không có, bị từ chối, hoặc nằm trong thư mục build. Câu nói tên thư mục và lý do, ví dụ ``cannot look in `~/Documents/code`: Documents, Desktop, Downloads and other protected folders are never cleaned``.

- [ ] **Bước 1: Test cả lệnh** trên home giả với `git` thật và một luật `verified` tự viết: danh sách đúng như ví dụ của thiết kế (sáu dòng, sáu trạng thái); JSON; tên có ký tự điều khiển được viết ra an toàn, ở cả hai dạng; `scan --projects` không đổi một byte hay thời gian nào trong home giả (`snapshot`), và không tạo thư mục nhật ký; `scan` không có `--projects` in ra y như trước; mỗi lỗi tham số có mã 2 và chưa quét gì.
- [ ] **Bước 2: Viết phần còn thiếu.** Câu của `Hold` nằm trong một chỗ dùng chung với cache, không chép `match` thành hai bản.
- [ ] **Bước 3: `explain cargo-target`** in tên thư mục, file ở cạnh, dấu, các mục quen thuộc, từng cách tạo lại với `Tested` và `Source` riêng. Id lạ thì liệt kê cả hai loại luật.
- [ ] **Bước 4: Bộ kiểm tra, commit** `feat(cli): show build folders in named projects`

### Task 8: `clean --projects`

**Files:** Modify `crates/cli/src/commands/{projects,clean}.rs`, `crates/cli/src/render/{projects,clean}.rs`, `crates/cli/tests/{projects,terminal}.rs`. Nếu `render/clean.rs` vượt giới hạn thì chuyển phần báo cáo dùng chung sang `render/report.rs`.

| Tham số | Kết quả |
|---|---|
| không có gì thêm | in danh sách, cho chọn từng thư mục (không mục nào chọn sẵn), kế hoạch, hỏi, dọn |
| `--dry-run` | kế hoạch của mọi mục chọn được, rồi `Nothing was changed.` |
| `--only <id>` | chỉ hiện loại đó để chọn |
| `--only <id> --yes` | dọn mọi mục chọn được của loại đó, không hỏi |
| `--yes` không có `--only` | mã 2: `with --projects, --yes needs --only: name what to remove` |
| `--only` với id của luật cache | mã 2: `` `npm-cache` is not about projects. For projects: ... `` |
| `--only` với id của luật dự án, không có `--projects` | mã 2: `` `cargo-target` needs --projects <FOLDER> `` |

- [ ] **Bước 1: Test cả lệnh:** từng dòng của bảng; mục bị giữ không làm mã thành 3, còn mục đã chọn mà bị bỏ qua thì có; hai `target` cùng luật, chọn một, cái kia còn nguyên; kế hoạch nói đường dẫn đầy đủ, `Cost`, và `To get it back: run ... in the project`; bằng chứng mất đi giữa kế hoạch và câu trả lời → không xoá, mã 3; nhật ký có đủ hai dòng; mọi lần chạy có thể xoá đều dùng `--permanent` trên home giả.
- [ ] **Bước 2: Viết phần còn thiếu,** dùng lại `carry_out`, câu hỏi và báo cáo đang có.
- [ ] **Bước 3: Test trong terminal giả** (`terminal.rs`): không chọn gì rồi Enter là huỷ, không dọn gì.
- [ ] **Bước 4: Bộ kiểm tra, commit** `feat(cli): remove chosen build folders`

### Task 9: Năm luật còn lại

**Files:** Create `rules/projects/{node-modules,python-venv,next-build,maven-target,sbt-target}/`. Modify `crates/platform/tests/rules.rs`, `README.md`, `README.vi.md`.

Nội dung lấy từ bảng 4.1 của thiết kế. Danh sách `known` lấy từ tài liệu của công cụ, **không** thêm tên của công cụ bên thứ ba. Tên nào chỉ chắc được sau khi thấy công cụ thật tạo ra thì để Task 11 đến 13 bổ sung.

`again` của `node-modules`:

| `file` | `mark` | `command` |
|---|---|---|
| `package-lock.json` | `.package-lock.json` | `npm ci` |
| `npm-shrinkwrap.json` | `.package-lock.json` | `npm ci` |
| `pnpm-lock.yaml` | `.modules.yaml` | `pnpm install --frozen-lockfile` |
| `yarn.lock` | `.yarn-integrity` | `yarn install --frozen-lockfile` |
| `yarn.lock` | `.yarn-state.yml` | `yarn install --immutable` |
| `bun.lock` | | `bun install --frozen-lockfile` |
| `bun.lockb` | | `bun install --frozen-lockfile` |
| `deno.lock` | `.deno/` | `deno ci` |

`mark` viết như `marks` của luật: có `/` ở cuối là thư mục, không có là file. Nó phải là một tên trơn, không có `*`.

`Recipe` có thêm `folder` (không bắt buộc): tên thư mục mà lệnh tạo ra. Có `folder` thì cách đó chỉ tính cho thư mục mang đúng tên ấy, nếu không thì coi như không có. `folder` phải là một trong `names` của luật, và hai cách chỉ trùng nhau khi `file`, `mark` và `folder` đều giống.

`again` của `python-venv`:

| `file` | `folder` | `command` |
|---|---|---|
| `uv.lock` | `.venv` | `uv sync` |
| `requirements.txt` | `.venv` | `python3 -m venv .venv && .venv/bin/pip install -r requirements.txt` |
| `requirements.txt` | `venv` | `python3 -m venv venv && venv/bin/pip install -r requirements.txt` |
| `poetry.lock` | `.venv` | `POETRY_VIRTUALENVS_IN_PROJECT=true poetry install` |
| `pdm.lock` | `.venv` | `pdm sync` |
| `Pipfile.lock` | `.venv` | `PIPENV_VENV_IN_PROJECT=1 pipenv sync` |

Danh sách `known`:

| Luật | Tên |
|---|---|
| `python-venv` | `bin/`, `lib/`, `include/`, `pyvenv.cfg`, `.gitignore`, `CACHEDIR.TAG`, `.lock`, `.project`. Không có `.Python`: virtualenv tạo nó dưới dạng liên kết, mà liên kết thì không bao giờ được coi là quen |
| `maven-target` | `classes/`, `test-classes/`, `generated-sources/`, `generated-test-sources/`, `maven-status/`, `maven-archiver/`, `surefire-reports/`, `failsafe-reports/`, `surefire/`. Không có `.jar` và `.war` |
| `sbt-target` | thư mục có `zinc/` hoặc `sbt-1.0/` ở trong, `streams/`, `global-logging/`, `task-temp-directory/`, `config-classes/`, `test-reports/`, `bg-jobs/`, `.history3`, `active.json`. Không có `out/` |

- [ ] **Bước 1: Test fixture** cho luật dự án, cùng kiểu với cache: `must_go`, `must_stay`, thêm `ignored` (nội dung `.gitignore`). Mỗi fixture có một thư mục **trùng tên nhưng không phải của công cụ**. Test: đúng những gì phải mất nằm trong thư mục chọn được; mọi lockfile của `again` đều có mặt trong một fixture; bỏ dấu hoặc file ở cạnh thì không còn chọn được; các luật dùng chung một tên thư mục đều có `known`; `target` của Cargo có thêm một mục lạ (`samples/x`) thì bị giữ.
- [ ] **Bước 2: Viết năm luật,** mỗi luật một commit `rule(<id>): add ...`, thân commit nói nguồn. `cost` nói phần không quay lại đúng như mục 4.1.
- [ ] **Bước 3: Bảng trong hai README,** ghi là chưa dọn được vì chưa thử. Bộ kiểm tra.

### Task 10: Tài liệu và bản dùng thử

**Files:** Modify `README.md`, `README.vi.md`, `CLAUDE.md`, `docs/{architecture,call-flow,demo,code-conventions}.md`, `crates/cli/examples/demo.rs`.

- [ ] README: `--projects` làm gì, bốn điều phải đúng trước khi một thư mục được chọn, không bao giờ chọn sẵn, giới hạn (Documents và Desktop, `node_modules` con trong monorepo, file lạ nằm sâu, thư mục build đặt chỗ khác). `call-flow.md` có sơ đồ cho luồng mới; `architecture.md` có cổng mới, `Proof`, `rules/projects`.
- [ ] Bản dùng thử có `~/code` với đủ sáu trạng thái, `check` và `reset` tính cả phần đó, và chạy được `scripts/demo.sh clean --projects target/demo/home/code` (đường dẫn đúng như chỗ demo để home giả).
- [ ] Commit `docs: explain build folders in projects`, `feat(cli): add projects to the demo`

### Task 11: Thử xoá thật: Cargo, Maven, sbt

**Files:** Create `scripts/verify/{projects-lib,cargo-target,maven-target,sbt-target}.sh`, `.github/workflows/verify-projects.yml` (chạy khi đẩy lên `verify-projects/**`, một job cho mỗi script). Modify `scripts/verify/lib.sh` (chỉ khi cần dùng chung), `scripts/check-verify.sh`.

**Mỗi lần thử,** theo thứ tự, dừng ở lỗi đầu tiên:

1. Cài công cụ thật, tạo dự án thật trong một repo Git, build, chạy thử được.
2. `scan --projects --json`: chọn được, đúng cách tạo lại, `at_least` lớn hơn 0.
3. Ghi vân tay của mọi file còn lại trong dự án và tên mọi file trong home.
4. `clean --only <id> --yes`: thư mục thành **một** mục trong Thùng rác. Chuyển nó về chỗ cũ, vân tay giống hệt, chạy lại được.
5. `clean --only <id> --yes --permanent`: dung lượng trống tăng ít nhất `at_least` trừ 4 MB; không gì khác mất hay đổi; nhật ký đủ.
6. Build hoặc cài lại bằng đúng `command` của luật, chạy được.
7. Các ca phải bị giữ, mỗi ca so lý do rồi thử `clean --only --yes` và thấy không mất gì: file đã commit ở trong; bỏ `.gitignore`; thư mục lạ ở tầng đầu; công cụ đang làm việc trong dự án.
8. Repo có `core.fsmonitor` trỏ tới một chương trình `sleep 60`: thư mục vẫn chọn được và câu trả lời đến ngay. Sandbox cấm ghi, nên một chương trình ghi dấu lại sẽ không chứng minh được gì.

- [ ] Chỉ mở khoá đúng `again` đang thử trong bản sao của máy ảo. Dòng cuối: `VERIFIED <id> [<file>] = "<app> <version>, macOS <version>, <ngày>"`.
- [ ] Mỗi script qua `bash -n`, shellcheck và `check-verify.sh` ở đây trước khi đẩy. Không chạy ở đây.
- [ ] Danh sách `known` được bổ sung theo những gì công cụ thật tạo ra, kèm log của lần chạy làm bằng chứng. Thử cả build nhiều kiểu (Cargo: `--release`, `--target`, `doc`, `test`, profile tự đặt; Maven: `package`; sbt: `test`, `package`).
- [ ] Commit `test: try the rules for Cargo, Maven and sbt for real`

### Task 12: Thử xoá thật: node_modules và Next.js

**Files:** Create `scripts/verify/node-modules-{npm,pnpm,yarn-classic,yarn,bun}.sh`, `scripts/verify/next-build.sh`. Modify workflow.

- [ ] Như Task 11 cho từng công cụ. `node-modules-npm` thử cả `package-lock.json` và `npm-shrinkwrap.json`. Có ít nhất một gói với phần chạy được trong `.bin`.
- [ ] Thêm các ca: lockfile chỉ có ở thư mục cha; monorepo (gốc dọn được, con bị giữ và được gom); `next dev` đang chạy từ gốc monorepo giữ được `apps/shop/.next`; pnpm báo `at_least` nhỏ và đúng dù `du` lớn, và kho của pnpm không đổi một byte.
- [ ] Commit `test: try the rules for node_modules and Next.js for real`

### Task 13: Thử xoá thật: môi trường Python

**Files:** Create `scripts/verify/python-venv-{uv,pip}.sh`. Modify workflow.

- [ ] Như Task 11 cho `uv.lock` và `requirements.txt`. Thêm: `pyproject.toml` không có lockfile → `no_record`; môi trường có gói cài kiểu `-e` từ một repo Git ở trong → bị giữ; `python` đang chạy từ môi trường → bị giữ; môi trường của `venv` tự có `.gitignore` ở trong mà dự án không bỏ qua nó → vẫn chọn được.
- [ ] Commit `test: try the rules for Python environments for real`

### Task 14: Mở khoá

- [ ] Mọi job của `verify-projects.yml` và `verify-rules.yml` xanh trên cùng một commit.
- [ ] Mỗi `again` đã thử một dòng `verified`, đúng bằng dòng `VERIFIED` trong log. Mỗi luật một commit `rule(<id>): record verification`. `poetry.lock`, `Pipfile.lock`, `bun.lockb` vẫn `pending`.
- [ ] Hai README: bảng luật và phần giới hạn theo đúng những gì đã thử. Thiết kế: trạng thái và mọi chỗ khác với bản đã làm.
- [ ] PR, CI xanh, review toàn nhánh, rồi gộp bằng cách đẩy đúng commit đã qua CI.
