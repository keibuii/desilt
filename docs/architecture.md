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
| `core` | Đọc luật, chốt chặn, tính dung lượng, lập và chạy kế hoạch | Gọi hệ điều hành, in ra màn hình, dùng `unsafe` |
| `platform` | Quét file, lấy thông tin file, đưa vào Trash, chạy lệnh chính chủ, ghi log | Quyết định cái gì được xoá, in ra màn hình |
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
│   │   ├── usage.rs            tính "at least" và "likely"
│   │   ├── checks.rs           các câu hỏi quyết định có được xoá không, dùng chung cho survey và clean
│   │   ├── survey.rs           use case: khảo sát
│   │   ├── plan.rs             biến lựa chọn thành kế hoạch
│   │   ├── clean.rs            use case: thực hiện kế hoạch
│   │   └── ports.rs            các trait mà platform phải viết
│   ├── platform/src/
│   │   ├── remover.rs          nơi duy nhất được xoá file
│   │   ├── tools.rs            nơi duy nhất được chạy chương trình khác
│   │   ├── journal.rs          ghi log
│   │   ├── macos/              getattrlistbulk, Trash, ứng dụng đang chạy
│   │   └── windows/            thêm ở bước 4 của bản thiết kế
│   └── cli/src/
│       ├── main.rs             chỉ nối các phần lại
│       ├── commands/           scan.rs, clean.rs, explain.rs
│       ├── prompt.rs           chọn mục, xác nhận
│       ├── render.rs           phần chung của mọi chữ in ra màn hình
│       └── render/             dòng của scan, JSON, nội dung của explain
├── rules/macos/<rule-id>/
│   ├── rule.toml               nội dung luật
│   └── fixture.toml            đường dẫn phải mất và phải còn
└── docs/
```

Ba gói Rust là `desilt-core`, `desilt-platform` và `desilt`. Phần `cli` mang tên `desilt` để `cargo install` cài đúng chương trình.

## Ba bảo đảm do trình biên dịch giữ

Các bảo đảm này không dựa vào việc người viết code có nhớ hay không. Tôi đã dựng một khung thử: vi phạm từng điều dưới đây đều bị báo lỗi biên dịch.

**1. Không thể xoá thứ chưa qua chốt chặn.** Hàm xoá chỉ nhận `ClearedPath`. Trường của nó là private, và chỉ `guard::clear` tạo ra được.

```rust
/// Passed the guard: may be measured and shown.
pub struct ApprovedPath { path: PathBuf, identity: FileIdentity }

/// Passed the guard again right before removal. Not Clone: one clearance, one removal.
pub struct ClearedPath { path: PathBuf, identity: FileIdentity }

pub fn approve(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal>
pub fn clear(approved: &ApprovedPath, fresh: PathFacts, policy: &Policy) -> Result<ClearedPath, Refusal>
```

**2. Mỗi lần kiểm tra chỉ dùng cho một lần xoá.** `ClearedPath` không sao chép được, và hàm xoá lấy luôn quyền sở hữu nó. Muốn xoá lần nữa thì phải kiểm tra lại.

**3. `scan` và `--dry-run` không có đường nào tới hàm xoá.** Các cổng được chia làm hai gói. Hai lệnh này chỉ nhận gói đọc.

```rust
/// Everything `scan` and `--dry-run` receive. Contains nothing that can change the disk.
pub struct ReadPorts<'a>  { paths, locator, meter, apps, space, prechecks }

/// Handed only to `clean::execute`.
pub struct WritePorts<'a> { remover, tools, journal }
```

Giới hạn cần biết: trình biên dịch bảo đảm mọi lần xoá **có** đi qua chốt chặn. Còn chốt chặn có đúng không, và phần viết trong `platform` có làm đúng lời hứa không, thì phải dựa vào test.

## Các cổng

| Cổng | Gói | Trả lời câu hỏi |
|---|---|---|
| `PathInspector` | đọc | Đường dẫn này là gì: inode, chủ sở hữu, có qua symlink không |
| `CacheLocator` | đọc | Cache của luật này đang nằm ở đâu |
| `UsageMeter` | đọc | Các file bên trong chiếm bao nhiêu |
| `RunningApps` | đọc | Ứng dụng có đang chạy không, có chương trình nào chạy từ trong một thư mục không |
| `DiskSpace` | đọc | Ổ đĩa còn trống bao nhiêu, có snapshot không |
| `Prechecks` | đọc | Cấu hình, dữ liệu và phiên bản của công cụ có cho phép xoá an toàn không |
| `Remover` | ghi | Đưa vào Trash, hoặc xoá thẳng |
| `ToolRunner` | ghi | Chạy lệnh chính chủ như `uv cache clean` |
| `Journal` | ghi | Ghi log |

Cổng mới chỉ được thêm khi có use case cần, và phải nằm đúng gói.

## Quét song song nằm ở đâu

Luồng nằm trong `platform`, phép tính nằm trong `core`. Mỗi luồng gom số liệu vào một `Usage` riêng rồi gộp lại bằng `Usage::merge`. Nhờ vậy `core` không cần khoá, và công thức được thử mà không cần ổ đĩa.

`Usage` phải giữ thông tin về clone và hard link chứ không chỉ một con số, vì dung lượng của hai mục không cộng thẳng được khi chúng dùng chung dữ liệu.

## Mở rộng

- **Thêm luật:** thêm một thư mục trong `rules/`. Không sửa code, trừ khi luật cần chương trình mới trong danh sách được phép, một `precheck` mới, hoặc một nơi nằm ngoài các thư mục cache đã biết. Danh sách thư mục đó nằm trong `policy_for`, nên một file luật không thể tự mở rộng nơi được xoá.
- **Thêm OS:** thêm một thư mục trong `platform` và viết các cổng. Nếu phải sửa `core` để chạy được trên OS mới thì xem lại cổng trước.
- **Thêm giao diện đồ hoạ:** thêm một phần ngang hàng với `cli`. `core` và `platform` giữ nguyên.
