# Thiết kế: dọn phần của Cargo khi `target` có thứ lạ

Bổ sung cho [thiết kế thư mục build](2026-12-26-project-folders-design.md), và thay một quyết định ở mục 4.2 của nó. **Trạng thái:** đã làm xong và mở khoá ngày 2026-12-28, sau một [lần thử](https://github.com/keibuii/desilt/actions/runs/52248038992) trên máy dùng một lần. Các bước làm: [kế hoạch](2026-12-28-parts-of-target-plan.md).

## 1. Vấn đề

Hôm nay, `target` có một mục mà Cargo không được biết là tạo ra thì cả thư mục bị giữ lại. Vài file của một script để trong `target` đủ để giữ hàng GB do Cargo build ra, và người dùng chỉ còn cách tự chạy `cargo clean`. Lệnh đó xoá luôn cả thứ lạ kia, không qua Thùng rác. Vậy là giữ cả thư mục lại đẩy người dùng tới cách làm kém an toàn hơn.

**Muốn có:** dọn thư mục mà chắc chắn Cargo tạo ra, để nguyên mọi thứ khác, và nói rõ cái gì còn lại.

**Coi là thất bại dù chạy được:** xoá thứ lạ, hoặc xoá một thư mục chỉ vì cái tên của nó.

## 2. Người dùng thấy gì

Các con số và tên là ví dụ. `samples` là thư mục người dùng tự để vào.

```
$ desilt scan ~/code

IN YOUR PROJECTS                 at least   last changed
  [ ] parser/target              5 MB       3 days ago; only `debug` and `release`, as `samples` is not known as something Cargo makes
```

```
$ desilt clean ~/code

Will move to the Trash (space is freed only once the Trash is emptied)
  Cargo build folder: frees at least 5 MB
    Cost: The next build takes much longer. ...
    /Users/you/code/parser/target, only `debug` and `release`
      at least 5 MB; everything else in it stays; to get it back, run `cargo build` in the project
```

- Một `target` vẫn là **một dòng** để chọn, và không bao giờ được chọn sẵn.
- Dung lượng chỉ tính phần sẽ xoá.
- `target` không có gì lạ thì như cũ: đi cả thư mục.
- Không có phần nào chắc chắn của Cargo thì như cũ: giữ lại, nói tên mục lạ.
- Khi luật chưa được thử thật, dòng đó vẫn hiện nhưng không chọn được: `shown only: removing a part of it has not been tested yet; only ...`.
- `scan --json` có thêm `parts`: danh sách đường dẫn sẽ xoá, hoặc `null` khi đi cả thư mục. Ai đọc JSON để tự xoá `path` thì phải xem trường này.

## 3. Phần nào được xoá

| Trong `target` | Khi có thứ lạ bên cạnh | Vì sao |
|---|---|---|
| Thư mục có file `.cargo-lock` ngay bên trong: `debug`, `release`, và profile tự đặt | **Xoá** | Cargo đặt file này vào thư mục của từng profile. `cargo clean --release` và `--profile <tên>` cũng xoá đúng cả thư mục đó |
| `doc`, `tmp`, `package`, `cargo-timings`, `flycheck0` | Giữ | Bên trong không có dấu nào, chỉ có cái tên. Đã có thứ lạ trong `target` thì tên chung như `tmp` hay `doc` không còn đáng tin |
| Thư mục của một nền tảng, như `x86_64-apple-darwin` | Giữ | Chỉ có `CACHEDIR.TAG`, mà công cụ khác cũng ghi file này |
| `CACHEDIR.TAG`, `.rustc_info.json` và file khác ở tầng đầu | Giữ | Rất nhỏ. Cargo không tạo lại `CACHEDIR.TAG` khi `target` còn đó, và mất nó thì các công cụ sao lưu không còn biết để bỏ qua `target` |
| Thứ lạ, liên kết, mọi thứ còn lại | Giữ | |

Đã thử với Cargo 1.100.1 trên một dự án trống: chuyển `debug` và `release` đi, build lại chạy được, thứ lạ còn nguyên. Chuyển cả `CACHEDIR.TAG` đi thì build xong nó không quay lại.

**Chỉ áp dụng cho `cargo-target`.** Môi trường Python thiếu một phần là hỏng. Maven và sbt không để dấu trong từng thư mục con.

## 4. Các hướng đã cân nhắc

| Hướng | Được | Mất |
|---|---|---|
| **A. Mỗi phần là một bước xoá riêng** (đề xuất) | `target/debug` đi qua đúng con đường của một thư mục build hôm nay. Chốt chặn và `remover.rs` không phải sửa | Mỗi phần là một mục riêng trong Thùng rác |
| B. Thêm một kiểu xoá: "làm trống thư mục này, trừ những thứ kia" | Một bước cho mỗi `target` | Thêm code vào đúng nơi nguy hiểm nhất, và sai danh sách "trừ" là mất dữ liệu |
| C. Chạy `cargo clean --profile` | Cargo tự biết phải xoá gì | Chạy Cargo trong dự án lạ, với cấu hình của dự án đó. Không qua Thùng rác. Đã bị loại ở thiết kế trước |
| D. Giữ như hôm nay | Không phải làm gì | Vấn đề ở mục 1 |

## 5. Cách hoạt động

```mermaid
flowchart TD
    mark["target có dấu của Cargo?"] -->|không| hold["Giữ lại, như hôm nay"]
    mark -->|có| foreign["Có thứ lạ ở tầng đầu?"]
    foreign -->|không| whole["Cả thư mục, như hôm nay"]
    foreign -->|có| parts["Có thư mục nào<br/>chứa .cargo-lock?"]
    parts -->|không| hold
    parts -->|có| ask["Git và chương trình đang chạy:<br/>hỏi về cả target"]
    ask -->|có gì đáng ngờ| hold
    ask -->|sạch| some["Chỉ các thư mục đó"]
```

- **Luật vẫn là dữ liệu.** `rule.toml` của `cargo-target` có thêm bảng `[parts]`, ghi dấu của một phần, `source` và `verified` riêng. Luật không có bảng này thì không bao giờ xoá một phần.
- **Git và chương trình đang chạy được hỏi về cả `target`,** như hôm nay. Thứ lạ mà Git thấy được, hoặc có chương trình chạy từ trong nó, thì cả thư mục bị giữ.
- **Repo bên trong chỉ được tìm trong phần sẽ xoá.** Một repo nằm trong thứ lạ không cản, vì nó ở lại.
- **Danh sách các phần được chốt trong kế hoạch.** Ngay trước khi xoá từng phần, mọi bằng chứng được hỏi lại: `target` vẫn có dấu, phần đó vẫn có `.cargo-lock`, vẫn là thư mục đã quét, không phải liên kết. Khác đi thì bỏ qua phần đó. Phần mới xuất hiện sau khi quét thì không đụng tới.
- **`Proof` nói về đúng phần đó,** không phải về `target`, nên không thể dùng nó để xoá cả thư mục.
- **Một phần lỗi thì các phần khác vẫn chạy,** và báo cáo nói phần nào còn lại. Nhật ký ghi từng phần.

## 6. Không làm

- Xoá thứ lạ, kể cả khi người dùng muốn. Họ tự chuyển nó đi hoặc dùng `cargo clean`.
- Dọn sâu hơn thư mục của profile, ví dụ chỉ `incremental`: cách sắp xếp ở đó là chuyện nội bộ của Cargo.
- Dọn `doc`, `tmp` và thư mục của nền tảng khi có thứ lạ. Có thể thêm sau, khi có dấu chắc chắn.

## 7. Kiểm thử và mở khoá

- `fixture.toml` có thêm một `target` vừa có `debug`, `release`, vừa có thứ lạ: hai thư mục đầu phải mất, còn lại phải nguyên.
- Test cho từng trường hợp **bị giữ**: thư mục tên `debug` không có `.cargo-lock`, `debug` là liên kết, `.cargo-lock` là thư mục hay liên kết, thứ lạ đã commit, chương trình chạy từ trong thứ lạ, `debug` bị thay bằng thư mục khác sau khi quét.
- Test rằng `Proof` của một phần không dùng được cho `target` hay cho phần khác.
- **Bắt đầu bằng `verified = "pending"`:** thấy được nhưng chưa dọn được. `scripts/verify/cargo-target.sh` thử trên máy dùng một lần của GitHub: build cả hai profile, để thứ lạ vào, dọn, so từng file còn lại, build lại. Qua rồi mới mở khoá, bằng một PR riêng.
- Đây là xoá nhiều hơn trước, nên là bản **minor**, và có trong mục "What is now removed" của ghi chú phát hành. Người đang chạy `--only cargo-target --yes` cũng sẽ dọn được nhiều hơn.

## 8. Rủi ro

- **File của người dùng nằm trong chính `debug` hay `release`** thì không thấy, và đi theo. Hôm nay cũng vậy khi dọn cả `target`. Có thứ lạ bên cạnh cho thấy người này hay để đồ trong `target`, nên khả năng đó cao hơn một chút. Vì vậy Thùng rác vẫn là mặc định, và kế hoạch nói rõ tên từng phần.
- **Thứ lạ cần tới phần đã xoá,** ví dụ một liên kết trỏ vào `debug`. Nó hỏng cho tới lần build sau.
- **Cargo đổi tên hoặc bỏ `.cargo-lock`.** Khi đó không nhận ra phần nào, và `target` bị giữ như hôm nay.
