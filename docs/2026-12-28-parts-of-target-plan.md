# Parts of `target` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Khi `target` có thứ lạ, `desilt` đề nghị và dọn đúng những thư mục trực tiếp chứa `.cargo-lock`, và để nguyên phần còn lại.

**Architecture:** Đường đi của "cả thư mục" không đổi: `judge` vẫn trả `Hold::Foreign`, `prove` vẫn từ chối. Trước khi đo, một bước mới hỏi `find_parts`; có phần nào thì `BuildFolder` mang các phần đó thay cho cả thư mục. Mỗi phần là một `Step` với `Subject::Part`, và cần `Proof` của riêng nó. `guard.rs` và `remover.rs` không sửa.

**Tech Stack:** như hiện nay, không thêm thư viện nào.

**Spec:** [thiết kế](2026-12-28-parts-of-target-design.md).

## Global Constraints

- Mọi điều cấm trong `CLAUDE.md`. Trên thư mục thật chỉ chạy `scan` và `--dry-run`. Không chạy `scripts/verify/` trên máy này.
- `guard.rs`, `remover.rs` và chữ ký của `prove` không đổi.
- `[parts]` của `cargo-target` giữ `verified = "pending"` trong PR này.
- Hàm tối đa 40 dòng, 4 tham số, 2 cấp lồng. `struct` tối đa 8 trường. File tối đa 400 dòng code.
- Bộ kiểm tra trong `CLAUDE.md` phải qua trước khi commit.

## Review Focus

1. Thứ lạ xuất hiện **sau** khi quét một `target` sạch: bước "cả thư mục" vẫn phải bị bỏ qua, không tự thu lại thành từng phần. → Task 3
2. `debug` là liên kết, hay `.cargo-lock` là thư mục hoặc liên kết: không phải là một phần. → Task 2
3. Một phần chứa repo, đọc không hết, hay thuộc người khác: phần đó ở lại, các phần kia vẫn đi. → Task 2
4. Repo nằm trong thứ lạ: không cản. → Task 2
5. `--permanent` với từng phần: cũng qua đủ các câu hỏi như khi vào Thùng rác. → Task 3

---

### Task 1: `[parts]` trong file luật

**Files:** `crates/core/src/rule/{project,project_file}.rs`, `crates/core/src/rule.rs`

**Produces:**

```rust
pub struct PartSigns { pub with: Vec<Sign>, pub evidence: Evidence }
pub struct ProjectRule { /* như cũ */ pub parts: Option<PartSigns> }
```

- [x] Test: đọc đủ `with`, `source`, `verified`; không có bảng thì `None`.
- [x] Test: từ chối `with` rỗng, `*`, có thư mục cha, nguồn không phải `https`, trường lạ, và `[parts]` mà không có `folder.known`.
- [x] Viết phần đọc. `with` đi qua `read_inside("parts.with", ...)`.

### Task 2: Quét tìm ra các phần

**Files:** Create `crates/core/src/evidence/parts.rs`, `crates/core/src/projects/parts.rs`. Modify `evidence.rs`, `projects.rs`. Test: `crates/core/tests/parts.rs`, `tests/support/site.rs`.

**Produces:**

```rust
// evidence/parts.rs
pub(crate) struct Parts<'r> { pub judged: Judged<'r>, pub folders: Vec<PathBuf> }
pub(crate) fn find_parts<'r>(rules: &'r [ProjectRule], folder: &Path, read: &ReadPorts<'_>) -> Option<(String, Parts<'r>)>;
// projects.rs
pub struct BuildFolder { /* target thành: */ pub targets: Vec<Target>, pub foreign: Option<String>, /* còn lại như cũ */ }
impl BuildFolder { pub fn usage(&self) -> Usage; pub fn parts(&self) -> Option<Vec<&Path>>; }
```

- [x] Test: `debug`, `release` có `.cargo-lock` cạnh `samples`: `hold: None`, đúng hai target, `foreign: Some("samples")`, dung lượng là của hai phần.
- [x] Test: không có thứ lạ thì vẫn là cả thư mục, `foreign: None`.
- [x] Test: không phần nào có dấu, dấu sai loại, `debug` là liên kết, luật không có `[parts]`: giữ `Hold::Foreign` như hôm nay.
- [x] Test: phần chưa được thử: `Hold::NotVerified`, vẫn có `targets` và `foreign`.
- [x] Test: phần bị chốt chặn từ chối, không đo được, chứa repo, đọc không hết: chỉ phần đó ở lại. Không còn phần nào thì `Hold::Foreign`.
- [x] Test: Git và chương trình được hỏi về cả thư mục, và câu trả lời xấu giữ tất cả. Repo trong thứ lạ không cản.
- [x] Viết `judge_parts` và `find_parts`. `find_offer` hỏi trước khi đo, để không thư mục nào bị đo hai lần: bản đầu tiên đo cả thư mục rồi mới đo từng phần, và chậm thấy rõ trên một `target` lớn.

### Task 3: Kế hoạch và việc xoá

**Files:** `crates/core/src/{plan,clean}.rs`, `clean/build_folder.rs`, `evidence/parts.rs`. Test: `crates/core/tests/parts.rs`.

**Produces:** `Subject::Part(ProjectRule, Recipe)`; `pub(crate) fn prove_part(rule, shown, part: &Path, read) -> Result<Proof, Hold>`.

- [x] Test: mỗi phần một bước, theo thứ tự tên; tổng dung lượng gộp chung.
- [x] Test: chạy kế hoạch thì chỉ có `TrashFolder(debug)`, `TrashFolder(release)`; với `--permanent` là `DeleteFolder`.
- [x] Test: ngay trước khi xoá, mất dấu của `target`, mất `.cargo-lock`, phần bị thay, thứ lạ bị Git thấy, có chương trình chạy từ `target`: bỏ qua đúng phần liên quan, với đúng lý do.
- [x] Test: phần mới có sau khi quét thì không bị đụng tới; một phần lỗi thì phần kia vẫn xong.
- [x] Test: thứ lạ có sau khi quét một `target` sạch: `Skipped(Foreign)`.
- [x] Tách phần chung của `prove` thành `confirm`, viết `prove_part`, nối vào `check_build_folder`.

### Task 4: Luật của Cargo

**Files:** `rules/projects/cargo-target/{rule.toml,fixture.toml}`, `crates/platform/tests/rules/projects.rs`, `crates/platform/tests/build_folders.rs`

- [x] `measured` trong fixture có thêm `debug/.cargo-lock`, `release/.cargo-lock` ở `must_go`; `samples` và `CACHEDIR.TAG` ở `must_stay`.
- [x] Các test về fixture xét theo target, không theo cả thư mục. Test mới: `[parts]` nào đã mở khoá phải được ghi tên trong test, hôm nay là không có.
- [x] Test trên ổ đĩa thật trong thư mục tạm: xoá hai phần, thứ lạ còn nguyên từng byte.

### Task 5: Màn hình và JSON

**Files:** `crates/cli/src/render.rs`, `render/{projects,plan,document,explain,samples}.rs`; test cạnh code và `crates/cli/tests/{projects,clean_projects}.rs`

- [x] `scan`: ``3 days ago; only `debug` and `release`, as `samples` is not known as something Cargo makes``.
- [x] Danh sách để chọn: thêm ``, only `debug` and `release` ``.
- [x] Kế hoạch: ``<đường dẫn>, only `debug` and `release` ``, rồi `everything else in it stays`.
- [x] Chưa mở khoá: `shown only: removing a part of it has not been tested yet`.
- [x] JSON: `parts` là danh sách đường dẫn, hoặc `null`.
- [x] `explain cargo-target` nói khi nào chỉ một phần được dọn, và phần đó đã được thử chưa.

### Task 6: Thử thật và tài liệu

**Files:** `scripts/verify/cargo-target.sh`, `docs/{architecture,call-flow}.md`, `docs/2026-12-26-project-folders-design.md`, `README.md`, `README.vi.md`

- [x] Script: để file lạ vào, dọn vào Thùng rác rồi xoá hẳn, so từng file còn lại, build lại. Chỉ chạy trên máy của GitHub.
- [x] Tài liệu nói đúng những gì đang chạy, gồm cả việc chưa mở khoá.
- [x] Chạy đủ bộ kiểm tra. `scan` trên thư mục thật để so thời gian trước và sau.

**Sau PR này:** chạy thử trên GitHub, rồi một PR riêng ghi `verified` và mở khoá.
