# desilt

Tìm cache trên máy Mac, và thư mục build trong dự án của bạn, cho biết thật sự lấy lại được bao nhiêu chỗ trống, và chỉ xoá những gì bạn chọn.

[English](README.md)

> **Chưa phát hành.** Chưa có gói cài sẵn, chỉ có mã nguồn. Từng luật đã được thử xoá thật trên máy Mac dùng một lần của GitHub (macOS 26.7.3, chip Apple), và `desilt explain <id>` cho biết phiên bản đã thử. Với [thư mục build trong dự án](#thư-mục-build-trong-dự-án) thì từng cách tạo lại được thử riêng, và thư mục có cách chưa được thử thì bị giữ lại. Hiện chỉ có bản cho macOS, Windows sẽ làm sau.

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
| `desilt scan <thư mục>` | Xem [thư mục build](#thư-mục-build-trong-dự-án) bên dưới một thư mục, không xem cache. Chỉ đọc. `.` là thư mục bạn đang đứng. Ghi nhiều thư mục để tìm ở tất cả. Dùng được với `--json`. |
| `desilt clean <thư mục>` | Cho chọn trong số đó, không chọn sẵn mục nào, hiện kế hoạch, hỏi lại, rồi mới dọn. |
| `desilt clean <thư mục> --dry-run` | Hiện kế hoạch cho mọi thư mục chọn được, và thư mục nào bị để yên, vì sao. Không thay đổi gì. |
| `desilt clean <thư mục> --only <id>,<id>` | Chỉ đưa ra thư mục của các luật này. Bạn vẫn phải chọn. |
| `desilt clean <thư mục> --only <id> --yes` | Lấy mọi thư mục chọn được của các luật này mà không hỏi. `--yes` mà không có `--only` thì không xoá gì. |

**Có hay không có thư mục:** `desilt clean` dọn cache trong cả home của bạn, dù bạn đang đứng ở đâu. `desilt clean .` dọn thư mục build bên dưới thư mục bạn đang đứng, và không đụng tới cache nào.

Trong danh sách: phím mũi tên để di chuyển, Space để chọn hoặc bỏ chọn, `a` để chọn hoặc bỏ chọn tất cả, Enter để xem kế hoạch, Esc để huỷ. Chưa có gì bị xoá trước khi bạn trả lời `y`.

**Thùng rác:** file được đưa vào Thùng rác, nên dọn Thùng rác xong mới có thêm chỗ trống. Với cache, chỉ những gì bên trong thư mục được đưa vào đó, nên thư mục vẫn còn và sẽ đầy lại khi chương trình của nó chạy. Những gì uv, npm, pip, pnpm và Go dọn bằng lệnh của chính chúng thì mất hẳn. Kế hoạch liệt kê riêng hai loại này.

**Mã thoát:** `0` là xong hoặc đã huỷ, `1` là thất bại, `2` là gõ sai lệnh, `3` là có mục bị bỏ qua hoặc không dọn được. Khi bạn chỉ định thư mục để tìm, thư mục build chỉ được liệt kê là đang bị giữ thì không tính.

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

## Thư mục build trong dự án

Với lập trình viên, thư mục build trong các dự án thường chiếm nhiều chỗ hơn cache: `target`, `node_modules`, `.venv` và `.next`. `desilt` chỉ tìm chúng bên dưới thư mục mà bạn chỉ định, và khi đó không xem cache nào.

`scan <thư mục>` chỉ xem. `clean <thư mục>` cho bạn chọn, hiện kế hoạch và hỏi lại, rồi đưa những gì bạn chọn vào Thùng rác. **Nó thật sự xoá thư mục khỏi dự án của bạn**, và mới chỉ được [thử trên các dự án nhỏ](#giới-hạn), nên hãy đọc kế hoạch trước khi trả lời `y`.

Đây là kết quả quét các dự án giả của [bản dùng thử](#thử-mà-không-sợ-mất-gì):

```
$ desilt scan ~/code

Looking for build folders in ~/code, which can take a while...

IN YOUR PROJECTS                 at least   last changed
  [ ] engine/target              6 MB       3 days ago
  [ ] parser/target              5 MB       12 days ago; only `debug`, as `samples` is not known as something Cargo makes
  [ ] shop/node_modules          4 MB       8 months ago
  [ ] old-tool/node_modules      3 MB       skipped: Git does not ignore everything in it
  [ ] shop/.next                 2 MB       8 months ago
  [ ] api/.venv                  1 MB       skipped: nothing here says which packages to install again

Nothing is selected for you.     Next: desilt clean ~/code
```

`last changed` là lần gần nhất có gì đó được ghi vào thư mục, tức lần build hoặc cài gần nhất. Đó không phải lần gần nhất bạn dùng nó.

**Không bao giờ có mục nào được chọn sẵn.** `clean <thư mục>` hiện danh sách với mọi dòng đều chưa chọn.

Một thư mục được liệt kê khi nó mang tên mà công cụ dùng, và có file của công cụ đó ở cạnh (`Cargo.toml`, `package.json`, `pom.xml`, v.v.). Môi trường Python không cần file nào ở cạnh, nhưng bên trong phải có `pyvenv.cfg`. Nó chỉ chọn được khi đúng cả bốn điều sau:

1. **Xét theo tên thì do công cụ tạo ra, và không có gì lạ bên trong.** Trong thư mục có dấu của công cụ (`node_modules` không cần, vì tên này do Node đặt ra). Với `target` và môi trường Python, mọi thứ ở tầng đầu phải mang tên mà công cụ được biết là dùng. Chỉ tên được xét, nên file của chính bạn nằm dưới một tên như vậy, ví dụ `target/doc`, `.venv/lib` hay `.venv/share/man`, được coi là của công cụ. `node_modules` và `.next` không bị xét từng mục. Khi `target` của Cargo có thứ lạ, chỉ những thư mục có `.cargo-lock` bên trong, như `debug` và `release`, được dọn, và mọi thứ khác trong đó ở lại.
2. **Có thứ để tạo lại nó.** Gói đã cài cần có danh sách ở ngay cạnh thư mục: một lockfile, hoặc `requirements.txt` với Python. `desilt` chỉ thấy là file đó có ở đấy. Nó không đọc file, nên file rỗng hay đã cũ vẫn qua. Với `node_modules`, bên trong còn phải cho thấy chính công cụ của lockfile đó đã cài, trừ Bun vì nó chỉ để lại dấu như vậy khi cài theo kiểu tách riêng (isolated installs), là mặc định cho workspace mới: ở cạnh lockfile của Bun không được có lockfile của công cụ khác. Khi các file ở cạnh, hoặc ở một thư mục phía trên trong cùng repo Git, là của nhiều công cụ, và công cụ nào trong số đó cũng có thể đã cài, thì thư mục bị giữ lại, vì lệnh của nhầm công cụ có thể chạy lỗi. Thứ do build tạo ra thì chỉ cần file của dự án.
3. **Git không thấy gì trong đó.** Không có gì trong đó đã commit hay đã stage, và không có gì mới mà lại không bị bỏ qua. Git không trả lời được thì thư mục bị giữ lại. Dự án không dùng Git thì qua, và dòng của nó ghi `not in Git`.
4. **Không đang được dùng.** Không chương trình nào chạy từ trong thư mục hay được gọi kèm đường dẫn của nó, và không công cụ cùng loại, như `cargo` hay `node`, đang làm việc trong dự án hay được gọi kèm một đường dẫn trong đó. Terminal đang mở ở đó thì không tính.

Thư mục cũng bị giữ lại khi nó chứa một repo hay một bản checkout (của Git, Subversion, Mercurial hoặc Jujutsu), không đọc được hết hoặc thuộc về người dùng khác. Thư mục bị giữ vẫn được liệt kê, kèm lý do. Liên kết không được đi theo và ổ đĩa khác được để yên, nên không thứ gì ở sau chúng được liệt kê.

Không có code nào trong dự án của bạn được chạy. Chương trình duy nhất được hỏi về chúng là Git, và nó không được ghi hay dùng mạng.

**Ngay trước khi xoá một thư mục, mọi điều được hỏi lại** cho riêng thư mục đó. Có gì đã đổi thì nó bị bỏ qua. Cả thư mục vào Thùng rác thành một mục, để bạn kéo ngược ra được. Khi chỉ dọn từng phần của `target` thì mỗi phần là một mục riêng. Vì nhiều thư mục trùng tên nhau ở đó, log `~/Library/Logs/desilt/operations.jsonl` ghi mỗi cái nằm ở đâu (`moved_to`). Với `--permanent` thì xoá thẳng.

| Mục | Id | Thư mục | Bạn mất gì |
|---|---|---|---|
| Thư mục build của Cargo | `cargo-target` | `target` | Lần build sau lâu hơn nhiều. Chương trình bạn đã build cũng nằm trong đó |
| Thư mục build của Maven | `maven-target` | `target` | Lần build sau lâu hơn. Báo cáo của các lần chạy test trước không quay lại |
| Thư mục build của Next.js | `next-build` | `.next` | Phải build lại ứng dụng, sau khi đã cài các gói của nó. Trang và dữ liệu mà nó tự lưu trong lúc chạy không quay lại như cũ |
| Gói đã cài của dự án | `node-modules` | `node_modules` | Phải cài lại các gói. Chỗ bạn sửa tay trong gói, gói được nối vào hoặc cài mà không ghi lại, và mọi thứ của riêng bạn trong thư mục sẽ mất. Code mà một công cụ sinh thêm vào trong gói không tự quay lại. Gói đã bị gỡ khỏi máy chủ, hoặc cần đăng nhập, có thể không cài lại được. `npm ci` cần đúng các cờ đã dùng khi tạo lockfile, như `--legacy-peer-deps` |
| Môi trường Python | `python-venv` | `.venv`, `venv` | Phải cài lại các gói. Gói bạn tự cài thêm mà không file nào ghi lại sẽ mất. Gói đã bị gỡ khỏi máy chủ, hoặc cần đăng nhập, có thể không cài lại được. `requirements.txt` có thể không ghi phiên bản, nên bản cài có thể khác. Gói chỉ ghi ở file khác, như `requirements-dev.txt`, hay do `pip install -e .[dev]` cài thêm thì không quay lại. `uv sync` và `poetry install` không cài các phần tuỳ chọn (extras) và các nhóm gói tuỳ chọn của dự án, và `uv sync` còn bỏ qua các thành viên khác của một workspace. Môi trường mới có thể dùng phiên bản Python khác, và gói có thể không cài được cho bản Python đó với đúng phiên bản đã ghi |
| Thư mục build của sbt | `sbt-target` | `target` | Lần build sau lâu hơn. Báo cáo của các lần chạy test trước và lịch sử gõ lệnh không quay lại |

Với thư mục build, những điều chưa làm được:

- Documents, Desktop, Downloads và các thư mục được bảo vệ khác bị từ chối, nên dự án để trong đó chưa dọn được. Thư mục bạn chỉ định phải nằm trong home, và không được là chính home.
- Trong monorepo chỉ `node_modules` có lockfile ở cạnh mới chọn được, thường là cái ở gốc. Cái của các gói con bị giữ lại, và được đếm chung trong một dòng.
- Ngoài repo Git thì không có gì cho biết dự án kết thúc ở đâu, nên `desilt` không tìm lockfile ở các thư mục phía trên. Một gói con được npm cài trước khi trở thành một phần của workspace pnpm thì khi đó vẫn hiện với lệnh `npm ci`. Việc tìm ở các thư mục phía trên dừng ở gốc của repo, nên submodule hay một repo nằm trong repo khác cũng không được tính tới.
- Dự án dùng uv hoặc PDM mà còn giữ `requirements.txt` thì bị giữ lại, vì pip cũng có thể đã cài vào `.venv` của nó, và `desilt` không biết được là công cụ nào.
- Thứ do Deno, PDM, Poetry hay Pipenv cài thì nhận ra được khi lockfile của công cụ đó ở ngay cạnh, và thứ do Bun cài với `bun.lockb` kiểu cũ cũng vậy. Việc xoá chúng chưa được thử, nên chúng bị giữ lại.
- Môi trường Python bị giữ lại khi một gói đặt một thư mục như `etc` hay `share` ngay ở tầng đầu, vì người dùng cũng để file riêng ở đó. Đã thấy với JupyterLab. `share` mà bên trong chỉ có `man`, thư mục chứa trang hướng dẫn, thì không tính, và matplotlib, PyTorch, IPython chỉ đặt đúng thứ đó. Pipenv đặt `src` ở đó, nên môi trường do nó tạo ra còn bị giữ vì lý do này nữa.
- File lạ nằm sâu hơn tầng đầu thì không thấy, và thứ bạn tự thêm vào trong `node_modules` hay `.next` cũng vậy. Đây là một lý do để giữ cách đưa vào Thùng rác.
- Khi `target` của Cargo có thứ lạ, `doc`, `tmp` và thư mục của các nền tảng khác cũng ở lại, vì bên trong không có gì cho biết chắc là Cargo tạo ra chúng. Chương trình đọc JSON phải xem `parts`: khi đó nó liệt kê những gì sẽ bị xoá, thay cho `path`.
- Thư mục build bạn đặt chỗ khác hoặc đặt tên khác (`CARGO_TARGET_DIR`, `distDir`) thì không tìm thấy.
- Dự án Maven đã đóng gói bị giữ lại, vì `desilt` không phân biệt được file `.jar` của nó với file bạn để vào. `target` của dự án dùng sbt 2 cũng bị giữ lại, còn `target` trong thư mục `project` của nó thì chọn được.
- Git là hệ quản lý phiên bản duy nhất được hỏi. Dự án dùng Subversion, Mercurial hay Jujutsu không kèm `.git`, hoặc cây làm việc để tách khỏi repo của nó như một số người làm với dotfiles, được coi là `not in Git`, nên thứ đã commit trong thư mục thì không thấy.
- Ngoài Git, `desilt` không thấy Maven đang chạy ở thư mục bao quanh một module. Trong một submodule, nó không thấy công cụ đang làm việc ở dự án bên ngoài.
- Một chương trình đang dùng thư mục có thể không được nhìn thấy khi nó được gọi với đường dẫn tương đối rồi sau đó đã đổi thư mục hiện hành, khi đường dẫn đó viết liền với một tuỳ chọn (`-dtarget/doc`) hay một đường dẫn bất kỳ đi qua liên kết, khi nó đã ghi đè lên các tham số của mình, khi nó chỉ mở một file trong thư mục đó, hoặc khi nó chạy trong container hay máy ảo.
- Không biết được mã nguồn của bạn còn build được hay không.

## Dữ liệu của bạn được bảo vệ thế nào

- Chỉ dọn trong các thư mục cache đã biết, và khi bạn chỉ định thư mục thì chỉ dọn thư mục build bên dưới nó. Documents, Desktop, Downloads, Pictures, iCloud Drive, Mail, Messages, keychain, `.ssh` và `Library/Application Support` (nơi trình duyệt lưu bookmark và mật khẩu) luôn bị từ chối, dù luật có ghi gì.
- Để yên một thư mục nếu nó được trỏ tới qua liên kết, nằm ở ổ đĩa khác, hoặc thuộc về người dùng khác. Thư mục sắp đưa vào Thùng rác mà chứa một repo hay một bản checkout ngoài dự tính của luật cũng được để yên.
- Bỏ qua cache của ứng dụng đang chạy. Microsoft Edge có thể còn chạy ngầm khoảng một phút sau khi bạn thoát, và trong lúc đó cache của nó vẫn bị bỏ qua.
- Ngay trước khi xoá, mọi thứ được kiểm tra lại. Thư mục đã bị thay bằng thư mục khác kể từ lúc quét thì bị bỏ qua.
- `scan` và `--dry-run` không hề nhận được phần code xoá file. Trình biên dịch kiểm tra điều này.
- Không xoá gì khi chạy bằng quyền root, không có code dùng mạng, không thu thập gì.
- Việc sắp xoá được ghi trước vào `~/Library/Logs/desilt/operations.jsonl`. Không ghi được thì không xoá.

**Không tool dọn dẹp nào an toàn tuyệt đối. Hãy có bản sao lưu.**

## Giới hạn

- Việc xoá mới chỉ được thử trên macOS 26.7.3, máy dùng chip Apple, và phần lớn chỉ với một phiên bản của mỗi chương trình. Việc đọc thì đã thử cả trên macOS 27.3.
- Trong các cache, chỉ mục Gói Cargo đã tải là đã được thử chuyển vào Thùng rác. Các luật cache khác dùng Thùng rác thì được thử với `--permanent`; tất cả dùng chung một đoạn code để chuyển file.
- Thư mục build được thử trên các dự án nhỏ tạo ra cho việc đó, mỗi cách tạo lại một lần: với Cargo, Maven, sbt 1, Next.js, npm, pnpm, Yarn 1 và 4, Bun, uv và pip. Mỗi thư mục được đưa vào Thùng rác rồi chuyển về chỗ cũ, sau đó xoá thẳng, rồi tạo lại bằng đúng lệnh mà `desilt` hiện ra, và dự án chạy lại được. Một `target` có thư mục của người khác để vào cũng đã được thử: chỉ `debug` và `release` bị dọn, mọi file khác còn y nguyên.
- Các trình duyệt được thử khi chưa có tài khoản nào đăng nhập vào chính trình duyệt, và không có extension do người dùng cài. Điều đã kiểm tra là việc dọn không làm đổi file nào trong hồ sơ trình duyệt, và sau đó cookie đăng nhập của một trang web thử, dữ liệu mà trang đó đã lưu và một bookmark vẫn còn.
- Cache mà bạn đã chuyển sang chỗ khác thì chỉ hiện lên, không dọn.
- Không tìm Docker image hay file trùng, và không gỡ ứng dụng.

## Thử mà không sợ mất gì

Trong thư mục mã nguồn này, `scripts/demo.sh` chạy chương trình thật trên một thư mục home giả, nên thử được cả `clean`:

```bash
scripts/demo.sh          # xem có gì để dọn
scripts/demo.sh clean    # chọn, xem kế hoạch, dọn
scripts/demo.sh check    # cái gì đã mất, file riêng còn đủ không
scripts/demo.sh reset    # đặt lại các file giả

scripts/demo.sh scan target/demo/home/code     # thư mục build của các dự án giả
scripts/demo.sh clean target/demo/home/code    # chọn trong số đó, dọn
```

Bản thử chiếm khoảng 210 MB trong `target/demo`. Đừng đặt file thật vào đó. [Xem thêm về bản dùng thử](docs/demo.md).

## Phát triển

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

Mỗi luật là một thư mục trong `rules/macos`, hoặc trong `rules/projects` với thư mục build: `rule.toml` ghi luật dọn gì kèm nguồn chính thức, `fixture.toml` liệt kê thứ phải mất và thứ phải còn.

Tài liệu: [thiết kế](docs/2026-12-26-desilt-design.md), [kiến trúc](docs/architecture.md), [luồng gọi hàm](docs/call-flow.md), [quy ước code](docs/code-conventions.md), [quy trình Git](docs/git-workflow.md).

## Giấy phép

Chưa có giấy phép, vì tool còn đang thử. Cho tới khi có, bạn xem được mã nguồn ở đây nhưng chưa được dùng lại hay phát hành lại.
