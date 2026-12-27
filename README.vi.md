# desilt

Tìm cache trên máy Mac, cho biết thật sự lấy lại được bao nhiêu chỗ trống, và chỉ xoá những gì bạn chọn.

[English](README.md)

> **Chưa phát hành.** Chưa có gói cài sẵn, chỉ có mã nguồn. Từng luật đã được thử xoá thật trên máy Mac dùng một lần của GitHub (macOS 26.7.3, chip Apple), và `desilt explain <id>` cho biết phiên bản đã thử. Hiện chỉ có bản cho macOS, Windows sẽ làm sau.

```
$ desilt scan

SAFE: comes back by itself       at least
  [x] Brave cache                4 MB
  [x] Cargo registry cache       3 MB
  [ ] Firefox cache              5 MB      skipped while Firefox or Firefox Developer Edition or Firefox Nightly is running
  [x] Go build cache             3 MB
  [x] Google Chrome cache        8 MB
  [x] Homebrew downloads         7 MB
  [x] Microsoft Edge cache       3 MB
  [x] npm download cache         3 MB
  [x] pip download cache         2 MB

REBUILD: you may have to download or build again
  [ ] Cargo Git sources          4 MB
  [ ] Go module cache            2 MB
  [ ] Gradle caches              11 MB
  [ ] Playwright browsers        5 MB      run `npx playwright install` afterwards
  [ ] pnpm package store         unknown   what it frees is known only after cleaning
  [ ] uv download cache          8 MB
  [ ] uv unused cache entries    unknown   what it frees is known only after cleaning
  [ ] Xcode derived data         9 MB

NOT RECOGNIZED: shown only, never deleted
      ~/Library/Caches/Some Other App 101 MB

Selected: at least 33 MB        Next: desilt clean
```

Đây là kết quả trên một thư mục home giả. Bạn có thể [tự thử](#thử-mà-không-sợ-mất-gì).

## Khác ở chỗ nào

- **Không hứa quá.** Các file trên máy Mac có thể dùng chung dữ liệu, nên cộng dung lượng từng file lại sẽ ra nhiều hơn số lấy lại được. Con số "at least" (ít nhất) chỉ tính phần dữ liệu của riêng các file được chọn.
- **Nói rõ vì sao xoá được.** `desilt explain <id>` cho biết thứ gì tạo ra file, chúng quay lại bằng cách nào, bạn mất gì, và nguồn chính thức.
- **Không đoán.** Thư mục lớn mà không luật nào nhận ra thì chỉ được hiện lên, không chọn để xoá được.

## Cài đặt

Chưa có trên Homebrew hay crates.io. Cần [Rust](https://rustup.rs) 1.100 trở lên, rồi chạy trong thư mục mã nguồn này:

```bash
cargo install --locked --path crates/cli
```

## Cách dùng

| Lệnh | Tác dụng |
|---|---|
| `desilt` hoặc `desilt scan` | Xem có gì để dọn. Chỉ đọc. |
| `desilt scan --personal` | Xem thêm dung lượng Downloads và Thùng rác. macOS có thể hỏi quyền. |
| `desilt scan --json` | In dạng JSON, dung lượng tính bằng byte. |
| `desilt explain <id>` | Xem toàn bộ thông tin của một luật. |
| `desilt clean` | Cho chọn, hiện kế hoạch, hỏi lại, rồi mới dọn. |
| `desilt clean --dry-run` | Chỉ hiện kế hoạch, không thay đổi gì. |
| `desilt clean --only <id>,<id>` | Chỉ làm với các luật này. |
| `desilt clean --yes` | Không hỏi. Không kèm `--only` thì dọn những mục `scan` đánh dấu `[x]`. |
| `desilt clean --permanent` | Xoá thẳng thay vì đưa vào Thùng rác. Không hoàn tác được. |

Trong danh sách: phím mũi tên để di chuyển, Space để chọn hoặc bỏ chọn, `a` để chọn hoặc bỏ chọn tất cả, Enter để xem kế hoạch, Esc để huỷ. Chưa có gì bị xoá trước khi bạn trả lời `y`.

**Thùng rác:** file được đưa vào Thùng rác, nên dọn Thùng rác xong mới có thêm chỗ trống. Những gì uv, npm, pip, pnpm và Go dọn bằng lệnh của chính chúng thì mất hẳn. Kế hoạch liệt kê riêng hai loại này.

**Mã thoát:** `0` là xong hoặc đã huỷ, `1` là thất bại, `2` là gõ sai lệnh, `3` là có mục bị bỏ qua hoặc không dọn được.

## Dọn được những gì

Nhóm **SAFE** tự quay lại và được chọn sẵn. Nhóm **REBUILD** có thể khiến bạn phải tải hoặc build lại lâu, và không bao giờ được chọn sẵn.

| Mục | Id | Nhóm | Cách dọn | Bạn mất gì |
|---|---|---|---|---|
| Cache của Brave | `brave-cache` | SAFE | Thùng rác | Trang web tải chậm hơn ở lần đầu |
| Cache của Google Chrome | `chrome-cache` | SAFE | Thùng rác | Trang web tải chậm hơn ở lần đầu |
| Cache của Microsoft Edge | `edge-cache` | SAFE | Thùng rác | Trang web tải chậm hơn ở lần đầu |
| Cache của Firefox | `firefox-cache` | SAFE | Thùng rác | Trang web tải chậm hơn ở lần đầu |
| Gói Cargo đã tải | `cargo-registry` | SAFE | Thùng rác | Lần build sau phải tải lại |
| File Homebrew đã tải | `homebrew-cache` | SAFE | Thùng rác | Cài lại đúng bản đó thì phải tải lại |
| Cache build của Go | `go-build-cache` | SAFE | `go clean -cache` | Lần build và chạy test sau lâu hơn |
| Gói npm đã tải | `npm-cache` | SAFE | `npm cache clean --force` | Lần cài sau phải tải lại |
| Gói pip đã tải | `pip-cache` | SAFE | `pip3 cache purge` | Lần cài sau phải tải lại |
| Mã nguồn Git của Cargo | `cargo-git` | REBUILD | Thùng rác | Repo đã biến mất khỏi máy chủ thì không tải lại được |
| Module Go đã tải | `go-module-cache` | REBUILD | `go clean -modcache` | Module đã biến mất khỏi máy chủ và proxy thì không tải lại được |
| Cache của Gradle | `gradle-cache` | REBUILD | Thùng rác | Lần build sau của mọi dự án lâu hơn nhiều. Thư viện đã biến mất khỏi máy chủ thì không tải lại được |
| Trình duyệt của Playwright | `playwright-browsers` | REBUILD | Thùng rác | Playwright ngừng chạy cho tới khi bạn chạy `npx playwright install` |
| Kho gói của pnpm | `pnpm-store` | REBUILD | `pnpm store prune` | Bạn phải chạy lại `pnpm install` trong dự án có liên kết vào kho này (global virtual store của pnpm) nếu dự án đã bị chuyển chỗ sau lần `pnpm install` gần nhất, hoặc nếu ổ đĩa chứa nó không được nối trong lúc dọn. Xoá phần không còn gì dùng, danh sách các gói mà pnpm đã biết, và các phiên bản pnpm không được dùng kể từ lần dọn trước. Cần pnpm 12.23 trở lên |
| Gói uv đã tải | `uv-cache` | REBUILD | `uv cache clean` | Lần cài sau phải tải lại. Gói bạn tự cài thêm vào môi trường nằm trong cache sẽ mất |
| Phần uv không còn dùng | `uv-cache-unused` | REBUILD | `uv cache prune` | Lần chạy sau của tool `uvx` hay script lâu hơn. Gói bạn tự cài thêm vào môi trường nằm trong cache sẽ mất |
| Dữ liệu build của Xcode | `xcode-derived-data` | REBUILD | Thùng rác | Lần build sau lâu hơn nhiều. Log và kết quả test cũ không quay lại |

Với `--projects <THƯ MỤC>`, `desilt` không quét cache mà tìm các thư mục build sau đây trong dự án của bạn, nhưng chưa dọn được mục nào, vì việc xoá chúng chưa được thử.

| Mục | Id | Thư mục | Dọn được chưa | Bạn mất gì |
|---|---|---|---|---|
| Thư mục build của Cargo | `cargo-target` | `target` | Chưa | Lần build sau lâu hơn nhiều. Chương trình bạn đã build cũng nằm trong đó |
| Thư mục build của Maven | `maven-target` | `target` | Chưa | Lần build sau lâu hơn. Báo cáo của các lần chạy test trước không quay lại |
| Thư mục build của Next.js | `next-build` | `.next` | Chưa | Phải build lại ứng dụng. Trang và dữ liệu mà nó tự lưu trong lúc chạy không quay lại như cũ |
| Gói đã cài của dự án | `node-modules` | `node_modules` | Chưa | Phải cài lại các gói. Chỗ bạn sửa tay trong gói, và gói được nối vào hoặc cài mà không ghi lại, sẽ mất. Code mà một công cụ sinh thêm vào trong gói không tự quay lại |
| Môi trường Python | `python-venv` | `.venv`, `venv` | Chưa | Phải cài lại các gói. Gói bạn tự cài thêm mà không file nào ghi lại sẽ mất |
| Thư mục build của sbt | `sbt-target` | `target` | Chưa | Lần build sau lâu hơn. Báo cáo của các lần chạy test trước và lịch sử gõ lệnh không quay lại |

## Dữ liệu của bạn được bảo vệ thế nào

- Chỉ dọn trong các thư mục cache đã biết. Documents, Desktop, Downloads, Pictures, iCloud Drive, Mail, Messages, keychain, `.ssh` và `Library/Application Support` (nơi trình duyệt lưu bookmark và mật khẩu) luôn bị từ chối, dù luật có ghi gì.
- Để yên một thư mục nếu nó được trỏ tới qua liên kết, nằm ở ổ đĩa khác, hoặc thuộc về người dùng khác. Thư mục sắp đưa vào Thùng rác mà chứa một repo Git ngoài dự tính của luật cũng được để yên.
- Bỏ qua cache của ứng dụng đang chạy. Microsoft Edge có thể còn chạy ngầm khoảng một phút sau khi bạn thoát, và trong lúc đó cache của nó vẫn bị bỏ qua.
- Ngay trước khi xoá, mọi thứ được kiểm tra lại. Thư mục đã bị thay bằng thư mục khác kể từ lúc quét thì bị bỏ qua.
- `scan` và `--dry-run` không hề nhận được phần code xoá file. Trình biên dịch kiểm tra điều này.
- Không xoá gì khi chạy bằng quyền root, không có code dùng mạng, không thu thập gì.
- Việc sắp xoá được ghi trước vào `~/Library/Logs/desilt/operations.jsonl`. Không ghi được thì không xoá.

**Không tool dọn dẹp nào an toàn tuyệt đối. Hãy có bản sao lưu.**

## Giới hạn

- Việc xoá mới chỉ được thử trên macOS 26.7.3, máy dùng chip Apple, và phần lớn chỉ với một phiên bản của mỗi chương trình. Việc đọc thì đã thử cả trên macOS 27.3.
- Việc chuyển vào Thùng rác mới chỉ được thử với mục Gói Cargo đã tải. Các luật khác dùng Thùng rác thì được thử với `--permanent`; tất cả dùng chung một đoạn code để chuyển file.
- Các trình duyệt được thử khi chưa có tài khoản nào đăng nhập vào chính trình duyệt, và không có extension do người dùng cài. Điều đã kiểm tra là việc dọn không làm đổi file nào trong hồ sơ trình duyệt, và sau đó cookie đăng nhập của một trang web thử, dữ liệu mà trang đó đã lưu và một bookmark vẫn còn.
- Cache mà bạn đã chuyển sang chỗ khác thì chỉ hiện lên, không dọn.
- Không tìm `node_modules`, thư mục build trong dự án, Docker image hay file trùng, và không gỡ ứng dụng.

## Thử mà không sợ mất gì

Trong thư mục mã nguồn này, `scripts/demo.sh` chạy chương trình thật trên một thư mục home giả, nên thử được cả `clean`:

```bash
scripts/demo.sh          # xem có gì để dọn
scripts/demo.sh clean    # chọn, xem kế hoạch, dọn
scripts/demo.sh check    # cái gì đã mất, file riêng còn đủ không
scripts/demo.sh reset    # đặt lại các file giả
```

Bản thử chiếm khoảng 180 MB trong `target/demo`. Đừng đặt file thật vào đó. [Xem thêm về bản dùng thử](docs/demo.md).

## Phát triển

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

Mỗi luật là một thư mục trong `rules/macos`: `rule.toml` ghi luật dọn gì kèm nguồn chính thức, `fixture.toml` liệt kê thứ phải mất và thứ phải còn.

Tài liệu: [thiết kế](docs/2026-12-26-desilt-design.md), [kiến trúc](docs/architecture.md), [luồng gọi hàm](docs/call-flow.md), [quy ước code](docs/code-conventions.md), [quy trình Git](docs/git-workflow.md).

## Giấy phép

Chưa có giấy phép, vì tool còn đang thử. Cho tới khi có, bạn xem được mã nguồn ở đây nhưng chưa được dùng lại hay phát hành lại.
