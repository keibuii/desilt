# Dùng thử trên dữ liệu giả

`scripts/demo.sh` chạy chính chương trình thật, nhưng trên một thư mục home giả trong `target/demo/home`. Nhờ vậy có thể thử cả lệnh dọn mà không đụng tới cache thật.

## Thử lần lượt

```bash
scripts/demo.sh                 # xem có gì để dọn
scripts/demo.sh explain gradle-cache
scripts/demo.sh clean           # chọn, xem kế hoạch, xác nhận, dọn
scripts/demo.sh check           # cache nào đã xoá, file riêng còn nguyên không
scripts/demo.sh reset           # đặt lại mọi file giả
```

Chương trình nhắc tới lệnh `desilt` ở đâu thì ở đây gõ `scripts/demo.sh`. `explain` mô tả bản chính thức, nên nó nói tới Thùng rác.

Trong danh sách của `clean`: phím mũi tên để di chuyển, Space để chọn hoặc bỏ chọn, `a` để chọn hoặc bỏ chọn tất cả, Enter để xem kế hoạch, Esc để huỷ. Chưa có gì bị xoá trước khi trả lời `y`.

Vài thứ đáng thử:

| Lệnh | Phải thấy |
|---|---|
| `scripts/demo.sh clean`, rồi trả lời `n` | `Cancelled. Nothing was changed.` |
| `scripts/demo.sh clean --dry-run` | Kế hoạch, và `Nothing was changed.` |
| `scripts/demo.sh clean --yes` | Chỉ dọn nhóm SAFE, không hỏi |
| `scripts/demo.sh clean --only gradle-cache` | Chỉ dọn Gradle, dù nó thuộc nhóm REBUILD |
| `scripts/demo.sh clean --only firefox-cache` | Bị bỏ qua, vì Firefox được giả vờ là đang chạy |
| Chọn cả hai mục uv | Chỉ một lệnh chạy, có dòng `Covers: uv unused cache entries` |
| `scripts/demo.sh scan --json` | Dữ liệu JSON |

## Vì sao không đụng tới dữ liệu thật

- Home giả là một thư mục cố định trong dự án. Bản dùng thử không lấy home từ biến `HOME`, và dừng lại khi gặp một liên kết trong đó thay vì ghi qua nó.
- `uv`, `npm`, `pip3`, `pnpm` và `go` ở đây là script giả. Mỗi script chỉ xoá đúng vài file giả, ghi bằng đường dẫn đầy đủ.
- `clean` luôn xoá thẳng, vì macOS sẽ đưa file vào Thùng rác **thật** của tài khoản, dù home là giả.
- Đây là bản debug, và bản debug từ chối dọn trong home thật của tài khoản, kể cả khi `HOME` trỏ vào một thư mục bên trong. Chỗ duy nhất ở đó được dọn là bên dưới thư mục `target` chứa chính bản debug này.

**Đừng đặt file thật hay liên kết tới file thật vào `target/demo`.** Dọn là xoá cả nội dung thư mục cache, kể cả file do bạn chép vào.

## Bản dùng thử không cho biết

- **Từng luật có an toàn với ứng dụng thật không.** Cache và công cụ ở đây đều là giả. Điều đó được thử riêng trên máy dùng một lần của GitHub, và `explain` cho biết phiên bản đã thử. Luật nào chưa thử thì bản chính thức khoá lại, còn ở đây được mở khoá chỉ để dùng thử.
- **Thùng rác.** Bản chính thức mặc định đưa file vào Thùng rác, trừ các mục do lệnh của công cụ tự dọn.
- **Tốc độ.** Home giả chỉ có vài chục file.

Bộ dữ liệu giả chiếm khoảng 180 MB. Xoá thư mục `target/demo` là gỡ hết.
