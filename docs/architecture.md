# Kiến trúc

Tài liệu này nói mã nằm ở đâu và vì sao. Tính năng thì xem [bản thiết kế](2026-12-26-desilt-design.md), thứ tự gọi hàm thì xem [call-flow.md](call-flow.md).

Ý chính: **phần quyết định xoá cái gì không tự chạm vào ổ đĩa, và phần chạm vào ổ đĩa không tự quyết định.**

## Ba phần

```mermaid
flowchart TD
    cli["<b>cli</b><br/>đọc tham số, hỏi người dùng, in kết quả"]
    platform["<b>platform</b><br/>gọi macOS / Windows"]
    core["<b>core</b><br/>luật, chốt chặn, tính dung lượng, kế hoạch"]
    cli --> platform
    cli --> core
    platform --> core
```

Mũi tên nghĩa là "được phép dùng". `core` không biết gì về hai phần kia. Khi cần thông tin từ ổ đĩa, `core` khai báo một trait (gọi là **cổng**), và `platform` viết phần thực hiện.

| Phần | Làm | Không được làm |
|---|---|---|
| `core` | Đọc luật, chốt chặn, xét bằng chứng của thư mục build, tính dung lượng, lập và chạy kế hoạch | Gọi hệ điều hành, in ra màn hình, dùng `unsafe` |
| `platform` | Quét file, tìm thư mục build, hỏi Git, lấy thông tin file, đưa vào Trash, chạy lệnh chính chủ, ghi log | Quyết định cái gì được xoá, in ra màn hình |
| `cli` | Đọc tham số, cho chọn mục, xác nhận, in kết quả, mã thoát | Chứa quy tắc nghiệp vụ, tự xoá file |

## Cây thư mục

```
desilt/
├── Cargo.toml                  workspace và luật lint chung
├── clippy.toml                 giới hạn hàm, danh sách hàm bị cấm
├── crates/
│   ├── core/src/
│   │   ├── rule.rs             luật đã đóng gói, tìm luật theo id
│   │   ├── rule/               kiểu của luật, phép kiểm tra, đọc TOML
│   │   ├── guard.rs            chốt chặn an toàn
│   │   ├── evidence.rs         thư mục build có đủ bằng chứng không, và `Proof`
│   │   ├── evidence/           lockfile của công cụ khác ở phía trên dự án, và phần nào của một thư mục build được đi riêng
│   │   ├── usage.rs            tính "at least" và "likely"
│   │   ├── checks.rs           các câu hỏi quyết định có được xoá không, dùng chung cho survey và clean
│   │   ├── survey.rs           use case: khảo sát cache
│   │   ├── projects.rs         use case: tìm thư mục build trong dự án
│   │   ├── projects/           đi qua các thư mục được chỉ định, và đề nghị từng phần khi có thứ lạ
│   │   ├── plan.rs             biến lựa chọn thành kế hoạch
│   │   ├── clean.rs            use case: thực hiện kế hoạch
│   │   ├── clean/              kiểm tra lại và xoá một thư mục build
│   │   └── ports.rs            các trait mà platform phải viết
│   ├── platform/src/
│   │   ├── remover.rs          nơi duy nhất được xoá file
│   │   ├── tools.rs            nơi duy nhất được chạy chương trình khác
│   │   ├── tools/              hỏi một chương trình, đọc lỗi của nó
│   │   ├── journal.rs          ghi log
│   │   ├── ahead.rs            làm nhiều việc cùng lúc, trước khi được hỏi tới từng việc
│   │   ├── macos/              getattrlistbulk, Trash, chương trình đang chạy, tìm thư mục build, hỏi Git
│   │   └── windows/            thêm ở bước 4 của bản thiết kế
│   └── cli/src/
│       ├── main.rs             chỉ nối các phần lại
│       ├── commands/           scan.rs, clean.rs, explain.rs, projects.rs
│       ├── prompt.rs           chọn mục, xác nhận
│       ├── render.rs           phần chung của mọi chữ in ra màn hình
│       └── render/             dòng của scan và của thư mục build, JSON, nội dung của explain
├── rules/macos/<rule-id>/
│   ├── rule.toml               nội dung luật
│   └── fixture.toml            đường dẫn phải mất và phải còn
├── rules/projects/<rule-id>/   luật cho thư mục build, cũng hai file đó
└── docs/
```

Ba gói Rust là `desilt-core`, `desilt-platform` và `desilt`. Phần `cli` mang tên `desilt` để `cargo install` cài đúng chương trình.

Luật trong `rules/projects` không nói tìm ở đâu. Nó nói một thư mục tên gì, cần file nào ở cạnh, dấu gì ở trong, tên nào quen thuộc ở tầng đầu, và những cách tạo lại. Mỗi cách tạo lại có `source` và `verified` riêng.

## Ba bảo đảm do trình biên dịch giữ

Các bảo đảm này không dựa vào việc người viết code có nhớ hay không. Tôi đã dựng một khung thử: vi phạm từng điều dưới đây đều bị báo lỗi biên dịch.

**1. Không thể xoá thứ chưa qua chốt chặn.** Hàm xoá chỉ nhận `ClearedPath` (nội dung của một cache) hoặc `ClearedFolder` (cả một thư mục build). Trường của chúng là private. Chỉ `guard::clear` tạo ra `ClearedPath`, chỉ `guard::clear_build_folder` tạo ra `ClearedFolder`.

```rust
/// Passed the guard: may be measured and shown.
pub struct ApprovedPath { path: PathBuf, identity: FileIdentity }

/// Passed the guard again right before removal. Not Clone: one clearance, one removal.
pub struct ClearedPath { path: PathBuf, identity: FileIdentity }

pub fn approve(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal>
pub fn clear(approved: &ApprovedPath, fresh: PathFacts, policy: &Policy) -> Result<ClearedPath, Refusal>

/// A whole build folder, which passed the guard again and has all its evidence.
pub struct ClearedFolder { path: PathBuf, identity: FileIdentity }

pub fn clear_build_folder(approved: &ApprovedPath, fresh: PathFacts, proof: Proof, policy: &Policy)
    -> Result<ClearedFolder, Refusal>
```

Một thư mục build còn cần `evidence::Proof`: bằng chứng vừa được hỏi lại đầy đủ cho đúng thư mục đó. Chỉ bước kiểm tra ngay trước khi xoá trong `core` tạo ra được nó, `cli` và `platform` thì không. `clear_build_folder` lấy luôn `Proof`, và từ chối nếu nó là của thư mục khác. Khi chỉ một phần của thư mục build được xoá (`Subject::Part`), `Proof` nói về đúng phần đó, nên không dùng được cho cả thư mục hay cho phần khác.

Không đường dẫn nào được duyệt theo cả hai kiểu: thứ `approve` coi là cache thì `approve_build_folder` từ chối, và ngược lại.

**2. Mỗi lần kiểm tra chỉ dùng cho một lần xoá.** `ClearedPath`, `ClearedFolder` và `Proof` không sao chép được, và hàm nhận chúng lấy luôn quyền sở hữu. Muốn xoá lần nữa thì phải kiểm tra lại.

**3. `scan` và `--dry-run` không có đường nào tới hàm xoá.** Các cổng được chia làm hai gói. Hai lệnh này chỉ nhận gói đọc.

```rust
/// Everything `scan` and `--dry-run` receive. Contains nothing that can change the disk.
pub struct ReadPorts<'a>  { paths, locator, projects, meter, apps, space, prechecks, git }

/// Handed only to `clean::execute`.
pub struct WritePorts<'a> { remover, tools, journal }
```

Giới hạn cần biết: trình biên dịch bảo đảm mọi lần xoá **có** đi qua chốt chặn. Còn chốt chặn có đúng không, và phần viết trong `platform` có làm đúng lời hứa không, thì phải dựa vào test.

## Các cổng

| Cổng | Gói | Trả lời câu hỏi |
|---|---|---|
| `PathInspector` | đọc | Đường dẫn này là gì: inode, chủ sở hữu, có qua symlink không |
| `CacheLocator` | đọc | Cache của luật này đang nằm ở đâu |
| `ProjectFinder` | đọc | Bên dưới một thư mục có những thư mục build nào, trong một thư mục có những tên gì |
| `Git` | đọc | Thư mục nằm trong repo nào, Git có thấy gì trong đó không |
| `UsageMeter` | đọc | Các file bên trong chiếm bao nhiêu |
| `RunningApps` | đọc | Ứng dụng có đang chạy không, có chương trình nào chạy từ trong một thư mục không, có công cụ nào đang làm việc trong một dự án không |
| `DiskSpace` | đọc | Ổ đĩa còn trống bao nhiêu, có snapshot không |
| `Prechecks` | đọc | Cấu hình, dữ liệu và phiên bản của công cụ có cho phép xoá an toàn không |
| `Remover` | ghi | Đưa vào Trash hoặc xoá thẳng: nội dung một cache, hay cả một thư mục build |
| `ToolRunner` | ghi | Chạy lệnh chính chủ như `uv cache clean` |
| `Journal` | ghi | Ghi log |

Cổng mới chỉ được thêm khi có use case cần, và phải nằm đúng gói.

## Quét song song nằm ở đâu

Luồng nằm trong `platform`, phép tính nằm trong `core`. Mỗi luồng gom số liệu vào một `Usage` riêng rồi gộp lại bằng `Usage::merge`. Nhờ vậy `core` không cần khoá, và công thức được thử mà không cần ổ đĩa.

`core` báo trước mọi việc giống nhau cho cổng trong một lần gọi (`measure_together`, `sees_any_of_each`), còn cổng tự chọn làm mấy việc cùng lúc. Phần chạy cùng lúc nằm trong `platform/src/ahead.rs`. Việc nào mất luồng giữa chừng thì được làm lại khi hỏi tới, hoặc là một lỗi, không bao giờ là một câu trả lời thiếu.

`Usage` phải giữ thông tin về clone và hard link chứ không chỉ một con số, vì dung lượng của hai mục không cộng thẳng được khi chúng dùng chung dữ liệu.

## Mở rộng

- **Thêm luật cho thư mục build:** thêm một thư mục trong `rules/projects`. Nơi tìm chỉ đến từ dòng lệnh, nên luật không tự mở rộng được.
- **Thêm luật cho cache:** thêm một thư mục trong `rules/macos`. Không sửa code, trừ khi luật cần chương trình mới trong danh sách được phép, một `precheck` mới, hoặc một nơi nằm ngoài các thư mục cache đã biết. Danh sách thư mục đó nằm trong `policy_for`, nên một file luật không thể tự mở rộng nơi được xoá.
- **Thêm OS:** thêm một thư mục trong `platform` và viết các cổng. Nếu phải sửa `core` để chạy được trên OS mới thì xem lại cổng trước.
- **Thêm giao diện đồ hoạ:** thêm một phần ngang hàng với `cli`. `core` và `platform` giữ nguyên.
