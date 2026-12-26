# Nghiên cứu luật dọn rác mới (macOS)

Ngày 2026-12-26. Bổ sung cho mục 6 của [thiết kế](2026-12-26-desilt-design.md). **Trạng thái:** đợt một (mục 2) và `uv cache prune` đã viết thành code và thử xoá thật trên máy ảo cùng ngày. Các phần còn lại vẫn là đề xuất.

## 1. Kết luận

- **Nên thêm trước 6 luật:** Homebrew, Cargo git, Gradle, Xcode DerivedData, Go build cache, Go module cache. Thêm một cách dọn nhẹ hơn cho uv (`uv cache prune`).
- **Đợt hai 8 luật nhỏ hơn:** pyright-python, Bun, node-gyp, Cypress, Puppeteer, CocoaPods, SwiftPM, Yarn 1.
- **Không nên dọn 7 chỗ** mà nhìn qua dễ tưởng là cache. Rõ nhất là `~/Library/Caches/Mozilla`: ở đó có thể có bản cập nhật Firefox đã tải xong và chờ khởi động lại.
- **Chỗ tốn nhiều nhất không phải cache:** ổ đĩa ảo của Colima có thể chiếm hàng chục GB. Tool hiện không nhắc tới nó. Nên có một mục "lớn, tự bạn quyết định", chỉ hiển thị.

Cách làm: đọc tài liệu và mã nguồn gốc của từng công cụ, rồi xem các thư mục đó trên một máy Mac thật. Chỉ đọc, không xoá gì.

Mọi luật mới bắt đầu với `verified = "pending"`: hiện trong `scan` nhưng chưa xoá được, cho đến khi được thử thật trên máy ảo.

## 2. Đợt một

| Luật | Chỗ dọn | Nhóm | Cách xoá | Căn cứ |
|---|---|---|---|---|
| Homebrew | `downloads`, `api`, `api-source`, `bootsnap` trong `~/Library/Caches/Homebrew` | SAFE | Trash | Hướng dẫn của [`brew cleanup`](https://github.com/Homebrew/brew/blob/main/Library/Homebrew/cmd/cleanup.rb): muốn xoá hết thì `rm -rf "$(brew --cache)"` |
| Cargo git | `~/.cargo/git/db`, `~/.cargo/git/checkouts` | REBUILD | Trash | [Cargo](https://doc.rust-lang.org/cargo/guide/cargo-home.html): "you can always remove any part of the cache" |
| Gradle | `~/.gradle/caches`, `~/.gradle/wrapper/dists` | REBUILD | Trash | [Gradle](https://docs.gradle.org/current/userguide/directory_layout.html) tự dọn hai chỗ này và đánh dấu chúng là cache bằng `CACHEDIR.TAG` |
| Xcode DerivedData | `~/Library/Developer/Xcode/DerivedData` | REBUILD | Trash | [Ghi chú phát hành Xcode 26](https://developer.apple.com/documentation/xcode-release-notes/xcode-26-release-notes): "Clean out the DerivedData for the project" |
| Go build cache | hỏi `go env GOCACHE` | SAFE | `go clean -cache` | [Go](https://pkg.go.dev/cmd/go#hdr-Remove_object_files_and_cached_files): "remove the entire go build cache" |
| Go module cache | hỏi `go env GOMODCACHE` | REBUILD | `go clean -modcache` | [Go](https://go.dev/ref/mod#go-clean-modcache): "usually the best way to remove the module cache" |

Điểm phải cẩn thận:

- **Homebrew: không dùng `brew cleanup`.** Lệnh đó gỡ luôn các phiên bản cũ của phần mềm đã cài, tức là nhiều hơn cache.
- **Homebrew: cũng không dọn cả thư mục,** dù chính Homebrew gợi ý `rm -rf`. Khi cài đè, nó cất file có sẵn của người dùng vào thư mục con `Backup` ở đó ([mã nguồn](https://github.com/Homebrew/brew/blob/main/Library/Homebrew/formula_installer.rb)).
- **Cargo git** chứa bản sao Git, nên luật phải khai báo `allow_git`. Nếu repo gốc trên mạng đã bị xoá thì không tải lại được, vì vậy xếp vào REBUILD.
- **Gradle:** không bao giờ dọn cả `~/.gradle`. Ở đó còn `gradle.properties` (thường có mật khẩu, khoá ký), `init.d` và `jdks`. Tài liệu Gradle không nói thẳng "xoá tay cả `caches` được", chỉ xoá mẫu [`build-cache-*`](https://docs.gradle.org/current/userguide/build_cache_performance.html). Vì vậy cần thử kỹ trên máy ảo, và phải chặn khi Gradle daemon đang chạy.
- **Xcode:** câu của Apple nói về một dự án cụ thể khi gặp lỗi, không phải lời khuyên dọn định kỳ. Không đụng `Archives` nằm ngay bên cạnh. Trong DerivedData có bản sao Git của các gói, nên cũng cần `allow_git`.
- **Go:** file trong module cache là chỉ đọc nên phải dùng lệnh của Go. Biến `GOFLAGS` của người dùng có thể thêm cờ khác vào lệnh, nên khi chạy phải tắt file cấu hình (`GOENV=off`) và đặt `GOFLAGS` thành một cờ vô hại (`-n=false`). Để rỗng thì Go vẫn đọc tiếp `$GOROOT/go.env`. `go clean -cache` giữ lại dữ liệu fuzz, nên khi có dữ liệu đó thì mục này chỉ hiển thị (đã xem trong [mã nguồn](https://github.com/golang/go/blob/master/src/cmd/go/internal/clean/clean.go)).

**uv:** luật `uv-cache` xoá cả cache bằng `uv cache clean`. [Tài liệu uv](https://docs.astral.sh/uv/concepts/cache/) có `uv cache prune`, chỉ bỏ phần không còn dùng và "safe to run periodically". Đề xuất thêm nó thành luật riêng, để luật cũ cho ai muốn xoá hết. Nhược điểm: không biết trước sẽ lấy lại được bao nhiêu, giống pnpm. Nó vẫn thuộc nhóm REBUILD: theo [mã nguồn](https://github.com/astral-sh/uv/blob/main/crates/uv-cache/src/lib.rs), nó xoá cả môi trường của `uvx` và các gói mà trong cache không còn gì trỏ tới.

## 3. Đợt hai

| Luật | Chỗ dọn | Nhóm | Căn cứ và lưu ý |
|---|---|---|---|
| pyright-python | `~/.cache/pyright-python` | SAFE | [README](https://github.com/RobertCraigie/pyright-python): tự tải Node và pyright lúc chạy. Không nói thẳng về việc xoá |
| Bun | hỏi `bun pm cache` | SAFE | [Bun](https://bun.com/docs/pm/cli/pm): `bun pm cache prune` bỏ gói tải về quá 30 ngày và giữ thư mục `links` mà dự án dùng `globalStore` cần. `bun pm cache rm` xoá cả `links`. Bun dùng clone nên có thể lấy lại ít hơn số này |
| node-gyp | `~/Library/Caches/node-gyp` | SAFE | [Mã nguồn](https://github.com/nodejs/node-gyp/blob/main/lib/configure.js): thiếu thì tự cài lại |
| Cypress | `~/Library/Caches/Cypress` | REBUILD | [Cypress](https://docs.cypress.io/app/references/command-line): sau khi xoá phải chạy `cypress install` |
| Puppeteer | `~/.cache/puppeteer` | REBUILD | [Puppeteer](https://pptr.dev/guides/configuration): nơi chứa trình duyệt. Phải cài lại như Playwright |
| CocoaPods | `~/Library/Caches/CocoaPods` | SAFE | [CocoaPods](https://guides.cocoapods.org/terminal/commands.html): `pod cache clean --all` |
| SwiftPM | `~/Library/Caches/org.swift.swiftpm` | SAFE | [SwiftPM](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageManagerDocs/Documentation.docc/Package/PackagePurgeCache.md): `swift package purge-cache`. Có bản sao Git |
| Yarn 1 | `~/Library/Caches/Yarn` | SAFE | [Yarn 1](https://classic.yarnpkg.com/lang/en/docs/cli/cache/): "It will be populated again". Lệnh cùng tên ở Yarn mới làm việc khác, nên dùng Trash |

Đáng làm nhưng nhỏ hoặc hẹp hơn, để sau: cache của `npx` (`npm cache npx rm`), nvm (`~/.nvm/.cache`), `pre-commit gc`, `conda clean --tarballs`, `hf cache prune`.

## 4. Cần thử hoặc cần đổi chốt chặn trước

| Chỗ | Vướng gì |
|---|---|
| Clang ModuleCache | [LLVM](https://clang.llvm.org/docs/Modules.html) nói trình biên dịch tự tạo lại khi cần. Nhưng thư mục nằm trong `/var/folders`, ngoài home, mà chốt chặn từ chối mọi thứ ngoài home. Cần mở đúng một ngoại lệ hẹp |
| `Microsoft Edge-headless` | Có vẻ là cache còn sót của Edge chạy ngầm khi test tự động. Không tìm được tài liệu nào của Microsoft |
| Cache tải về của Colima | Có lệnh [`colima prune`](https://github.com/abiosoft/colima/blob/main/cmd/prune.go), nhưng chưa rõ máy ảo đang dùng có cần lại file này không |

## 5. Không dọn

| Chỗ | Lý do |
|---|---|
| `~/Library/Caches/Mozilla` | Có thể là bản cập nhật Firefox đã tải và giải nén, chờ khởi động lại. Mole 1.78.0 tính nó vào phần dọn được |
| `~/Library/Caches/JetBrains` | [JetBrains](https://www.jetbrains.com/help/idea/directories-used-by-the-ide-to-store-settings-caches-plugins-and-logs.html): chứa cả Local History. Đã bị chặn trong code |
| `~/.m2/repository` (Maven) | [Maven](https://maven.apache.org/guides/introduction/introduction-to-repositories.html): có cả bản build "you have not yet released", không tải lại được |
| `~/Library/Caches/pypoetry` | [Poetry](https://python-poetry.org/docs/configuration/) đặt môi trường ảo của các dự án ngay trong đó |
| `~/Library/Logs` | Không có tài liệu chính thức. Log cần khi nhờ hỗ trợ. |
| Cache trong `Library/Application Support` (VS Code, Slack...) | Nằm cạnh đăng nhập và dữ liệu thật. VS Code [tự dọn](https://github.com/microsoft/vscode/blob/main/src/vs/code/electron-utility/sharedProcess/contrib/codeCacheCleaner.ts) bản cũ sau khoảng 3 tháng |
| Bản sao lưu iPhone | [Apple](https://support.apple.com/en-us/108809): "After you delete a backup, you can't recover it" |

## 6. Mục lớn, chỉ hiển thị

Đây không phải cache nên tool không được đề nghị xoá. Nhưng chúng chiếm nhiều hơn mọi cache cộng lại, và người dùng nên biết.

| Chỗ | Người dùng có thể làm gì |
|---|---|
| Ổ đĩa ảo của Colima | [Colima](https://github.com/abiosoft/colima/blob/main/docs/FAQ.md): `colima ssh -- sudo fstrim -a` trả lại phần trống, không xoá dữ liệu |
| Các bản Rust | Gỡ bản không dùng bằng `rustup toolchain uninstall` |
| Node trong nvm | Gỡ bản không dùng bằng `nvm uninstall` |
| Các bản Claude Code | Chưa nghiên cứu cách dọn |

## 7. Việc cần làm trong code

1. **Chỉ thêm file luật:** Homebrew, pyright-python, node-gyp, Cypress, Puppeteer, CocoaPods, SwiftPM, Yarn 1. Các thư mục này đã nằm trong vùng cho phép.
2. **Thêm chỗ được phép vào chốt chặn:** `~/.cargo/git/db`, `~/.cargo/git/checkouts`, `~/.gradle/caches`, `~/.gradle/wrapper/dists`, `~/Library/Developer/Xcode/DerivedData`, thư mục mặc định của Go và Bun.
3. **Thêm lệnh vào `OWNER_TOOLS`:** `go` (hai lệnh), `bun`, `uv cache prune`. Hiện mỗi công cụ chỉ có một cách dọn, nên phải cho phép nhiều hơn một.
4. **Mục "lớn, chỉ hiển thị"** là tính năng mới, cần thiết kế riêng.

Mỗi luật vẫn cần thư mục home giả để test và một lần thử thật trên máy ảo, như mọi luật hiện có.
