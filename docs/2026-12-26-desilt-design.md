# Thiết kế: desilt

Ngày: 2026-12-26 · Trạng thái: đã duyệt 2026-12-26

Tài liệu liên quan: [kế hoạch triển khai](2026-12-26-desilt-plan.md) · [kiến trúc](architecture.md) · [luồng gọi hàm](call-flow.md) · [quy ước code](code-conventions.md) · [quy trình Git](git-workflow.md)

## 1. Làm gì và vì sao

Một CLI mã nguồn mở, chạy trên macOS rồi tới Windows, tìm rác và cache trong ổ đĩa rồi gợi ý xoá mà không đụng tới dữ liệu quan trọng. Yêu cầu gốc: nhanh, nhẹ, phân tích chính xác.

Mole đã làm gần giống vậy và miễn phí. Tool này chỉ đáng tồn tại nếu hơn ở hai điểm:

1. **Không báo khống số GB lấy lại được**, kể cả khi file dùng chung dữ liệu (APFS clone, hard link).
2. **Nói rõ vì sao xoá được**: ai tạo ra, tạo lại bằng cách nào, mất gì.

Người dùng đầu tiên: người quen dùng terminal, nhất là lập trình viên.

### Số liệu đã đo (máy ảo của GitHub: Apple M1, 3 nhân, macOS 26.7.3, ngày 2026-12-27)

| Phép đo | Kết quả |
|---|---|
| Quét 3 dự án giả có `node_modules`, 256.000 file | Trung vị 1,5 giây (1,4 đến 1,6). `du`: 3,5 giây (3,4 đến 4,6) |
| Quét 40 kho Git nhỏ, 44.000 file, có hỏi Git | Trung vị 1,3 giây (1,1 đến 1,4) |
| Cache `uv` 0.13.15, 7.000 file, một dự án đang dùng chung dữ liệu | `du` báo 538 MB. `desilt` báo lấy lại được ít nhất 215 MB. Xoá xong, dung lượng trống tăng 216 MB |

Hai dòng đầu: cache ấm, mỗi bên 5 lượt xen kẽ. Trước khi đo nhiều thư mục và hỏi nhiều kho Git cùng lúc, và trước khi bỏ bớt câu hỏi về dung lượng riêng (mục 5.4), hai lần quét đó mất 4,0 và 3,9 giây trên cùng máy.

Thử công thức trên một ổ APFS ảo, file 100 MB, so với dung lượng trống thật sau khi xoá:

| Tình huống | Ít nhất | Nhiều khả năng | Thực tế |
|---|---|---|---|
| Chọn cả hai bản clone | 0 | 100 | 100 |
| Chọn hai bản clone, còn một bản **đã sửa 10 MB** ở ngoài | 0 | **100 (sai)** | 10 |
| Chọn một file, còn một bản đã sửa ở ngoài | 10 | 10 | 10 |
| Chọn cả bản gốc và bản đã sửa | 20 | 20 | 110 |
| Còn một hard link ở ngoài | 0 | 0 | 0 |

Vì vậy chỉ mức "ít nhất" được dùng làm con số chính: nó có thể thấp hơn thực tế, nhưng không ca nào vượt thực tế.

## 2. Phạm vi

**Bản 1 (macOS):** các lệnh `scan`, `clean`, `explain` và bộ luật ở mục 6.

**Không làm trong bản 1:** giao diện đồ hoạ, gỡ ứng dụng, tìm file trùng, "tăng tốc máy", dọn registry, tiến trình chạy nền, thu thập dữ liệu người dùng, tự cập nhật, chạy bằng `sudo`, Docker image.

**Thư mục build trong các dự án** (`node_modules`, `target`...) có [thiết kế riêng](2026-12-26-project-folders-design.md).

**Coi là thất bại dù chạy được:**
- Xoá mất một file người dùng cần.
- Báo số GB cao hơn thực tế.
- Gợi ý xoá thứ mà tool không nhận ra, chỉ vì tên có chữ "cache".
- Dùng lời lẽ doạ người dùng ("máy bạn đang gặp nguy hiểm").

## 3. Các hướng đã cân nhắc

| Hướng | Được | Mất |
|---|---|---|
| **Viết mới bằng Rust (đã chọn)** | Một bộ code cho hai OS, tự chọn giấy phép, luật là dữ liệu dễ đóng góp | Tốn công nhất, ban đầu ít luật hơn Mole |
| Fork Mole | Có sẵn nhiều luật | Khoảng 85.000 dòng Shell và Go chỉ riêng macOS, buộc theo GPL-3.0 |
| Gửi bản sửa cho Mole | Ít việc nhất | Không có tool riêng |

Không chép code của Mole (GPL-3.0) hay luật của winapp2 (CC-BY-SA-4.0). Luật được viết lại từ tài liệu chính thức của từng ứng dụng.

## 4. Người dùng thấy gì

```
$ desilt scan

SAFE: comes back by itself                    at least
  [x] Microsoft Edge cache    1.6 GB
  [x] Cargo registry          1.0 GB
  [ ] Firefox cache           1.1 GB   skipped while Firefox is running

REBUILD: you may have to download or build again
  [ ] uv cache                1.5 GB   likely 2.6 GB (du says 26.3 GB, mostly shared copies)
  [ ] Playwright browsers     572 MB   run `npx playwright install` afterwards

NOT RECOGNIZED: shown only, never deleted
      ~/Library/Caches/colima 317 MB

Selected: at least 2.6 GB        Next: desilt clean
```

Các con số trên là ví dụ. Dung lượng hiển thị theo hệ thập phân giống Finder (1 GB = 1.000.000.000 byte), nên cao hơn khoảng 7% so với số GiB của `du -h`.

| Lệnh | Hành vi |
|---|---|
| `scan` | Chỉ đọc. In kết quả dần theo từng luật. Có `--json`. Khi hỏi `uv`, `npm`, `pip3`, `pnpm`, `go` vị trí cache, hay hỏi `pnpm` phiên bản, tool chạy chúng trong sandbox của macOS, bị cấm ghi và cấm mạng. |
| `scan --personal` | Thêm dung lượng Downloads và Trash, chỉ để xem. Tách riêng vì macOS có thể hỏi quyền. |
| `clean` | Quét, cho chọn mục, hỏi xác nhận một lần, xoá, rồi báo kết quả. |
| `clean --dry-run` | In đúng những gì sẽ làm, không thay đổi gì. |
| `clean --only <id,...>` | Chỉ làm với các luật được nêu tên. |
| `clean --yes` | Bỏ qua câu hỏi. Chỉ áp dụng cho những mục `scan` chọn sẵn (nhóm SAFE, không bị giữ), trừ khi nêu tên bằng `--only`. |
| `clean --permanent` | Xoá thẳng thay vì đưa vào Trash. |
| `explain <id>` | In toàn bộ nội dung luật, kèm link nguồn. |

### Ba nhóm

- **SAFE:** ứng dụng tự tạo lại, người dùng không phải làm gì, chỉ chậm hơn ở lần đầu. Chọn sẵn.
- **REBUILD:** người dùng có thể phải tự chạy lệnh, chờ tải hay build lâu, hoặc có cấu hình khiến việc xoá gây hỏng mà tool không phát hiện chắc chắn được. Không chọn sẵn, luôn ghi rõ việc phải làm.
- **NOT RECOGNIZED:** thư mục trên 100 MB nằm ngay dưới `~/Library/Caches` và `~/.cache` mà không luật nào nhận. Chỉ hiển thị, không có cách nào chọn để xoá.

## 5. Cách hoạt động

```mermaid
flowchart TD
    subgraph scan["scan: chỉ đọc"]
        direction LR
        rules["Luật (TOML)<br/>đóng gói trong binary"] --> find["Tìm<br/>đường dẫn"] --> guard["Chốt chặn<br/>an toàn"] --> walk["Quét<br/>song song"] --> size["Tính dung lượng<br/>lấy lại được"]
    end
    subgraph clean["clean: thay đổi ổ đĩa"]
        direction LR
        choose["Người dùng<br/>chọn"] --> log["Ghi log<br/>việc sắp làm"] --> again["Kiểm tra lại<br/>chốt chặn"] --> remove["Xoá, hoặc gọi<br/>lệnh chính chủ"] --> measure["Ghi kết quả,<br/>đo lại dung lượng"]
    end
    scan --> clean
```

Mã chia làm ba phần: lõi (luật, chốt chặn, tính toán), phần riêng cho từng OS, và CLI. Mọi lời gọi hệ thống không an toàn chỉ nằm trong phần OS.

### 5.1 Luật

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
source = "https://..."
verified = "Edge <version>, macOS <version>, <date>"
```

- Mọi trường trên đều bắt buộc. Thiếu trường hoặc gõ sai tên trường thì build thất bại. Nguồn phải là tài liệu chính thức của ứng dụng hoặc của OS.
- `verified` ghi lại một lần thử thật trên máy ảo dùng một lần: xoá, mở lại ứng dụng, xác nhận dữ liệu người dùng còn nguyên. Quy định chung của Apple về thư mục Caches **chưa đủ** làm căn cứ nếu thiếu lần thử này, vì Playwright và Colima cũng nằm ở đó mà không tự tạo lại. Luật chưa thử ghi `verified = "pending"`: vẫn hiển thị trong `scan` nhưng không chọn để xoá được.
- `action` là `trash` hoặc `command`. Với `command`, luật khai báo chương trình và tham số cố định. Danh sách lệnh được phép, **gồm cả tham số**, nằm trong code. File luật chỉ chọn một lệnh trong danh sách đó, không tự đặt ra lệnh mới.
- Luật `command` dùng `location.ask` thay cho `location.paths`: lệnh hỏi chính công cụ đó xem cache đang ở đâu (ví dụ `uv cache dir`). Chốt chặn và phép tính dung lượng chạy trên đường dẫn trả về, không chạy trên đường dẫn đoán. Không hỏi được, hoặc chốt chặn từ chối, thì mục đó chỉ hiển thị.
- Một chương trình có thể có nhiều cách dọn, ví dụ `go clean -cache` và `go clean -modcache`. Mỗi cách là một mục riêng trong danh sách. Lệnh hỏi và lệnh dọn của một luật phải thuộc cùng một mục.
- Hai luật tìm thấy cùng một thư mục, hoặc thư mục này nằm trong thư mục kia, thì cả hai bị giữ lại. Ngoại lệ duy nhất: hai lệnh của cùng một chương trình trên đúng một thư mục, trong đó một lệnh dọn hết và một lệnh chỉ dọn một phần (`uv cache clean` và `uv cache prune`). Lệnh dọn một phần không được đo dung lượng, nên không có gì bị tính hai lần. Người dùng chọn cả hai thì chỉ lệnh dọn hết được chạy, vì nó đã gồm phần kia.
- Luật có thể khai báo `precheck`, tên của một phép kiểm tra viết sẵn trong code. Không đạt thì mục đó chỉ hiển thị.
- `paths` chỉ cho `*` thay cho cả một cấp thư mục, hoặc ở cuối một phần đầu cố định kết thúc bằng `-` hay `_`, ví dụ `chromium-*`. Không cho `**`, và không cho `*` ở chỗ khác trong tên.
- Luật được đóng gói lúc build. Bản 1 không tải luật từ mạng và không đọc luật do người dùng tự viết, vì một luật xấu tương đương với một lệnh xoá từ xa.

### 5.2 Chốt chặn an toàn

Nằm trong code, chạy sau khi luật đã khớp. Luật không thể vượt qua. Từ chối một đường dẫn nếu:

- Nó không nằm trong một thư mục cache đã biết: bên trong `~/Library/Caches` và `~/.cache`, hoặc `~/.npm/_cacache`, `~/Library/pnpm/store`, `~/.cargo/registry/cache`, `~/.cargo/registry/src`, `~/.cargo/git/db`, `~/.cargo/git/checkouts`, `~/.gradle/caches`, `~/.gradle/wrapper/dists`, `~/Library/Developer/Xcode/DerivedData`, `~/go/pkg/mod`. Danh sách này nằm trong code. Cache mà người dùng đã chuyển sang chỗ khác thì chỉ hiển thị, không xoá. (Thêm ngày 2026-12-26, khi viết chốt chặn: danh sách cấm không thể kể hết những chỗ quan trọng như mã nguồn, Dropbox hay `~/.aws`.)
- Nó trùng, nằm trong, hoặc **chứa** một vị trí được bảo vệ: Documents, Desktop, Downloads, Pictures, Movies, Music, iCloud Drive, `Library/CloudStorage`, Keychains, Mail, Messages, `.ssh`, `.gnupg`, và `Library/Application Support`. Kèm ba chỗ có dữ liệu thật nằm trong thư mục cache: `~/Library/Caches/JetBrains`, `~/.cache/huggingface/token` và `~/.cache/huggingface/stored_tokens`. Nếu một vị trí được bảo vệ là symlink, thư mục thật mà nó trỏ tới cũng được bảo vệ.
- Nó là thư mục home, hoặc nằm ngoài home.
- Nó hoặc một thư mục cha bên dưới home là symlink.
- Nó nằm ở ổ đĩa khác hoặc thuộc về người dùng khác.
- Bên trong có một repo Git (`.git` là thư mục hoặc file, hoặc bare repo) hay một thư mục `.svn`, `.hg`, `.jj`, hoặc có phần không đọc được nên không loại trừ được điều đó, trừ khi luật khai báo rõ kèm lý do. Trường hợp này chỉ áp dụng cho `action = "trash"`.

### 5.3 Quét

- macOS: `getattrlistbulk`, nhiều luồng, không đi theo symlink, không sang ổ khác.
- Chỉ quét vị trí có luật và hai thư mục cache ở mục 4, không quét cả ổ.
- Thư mục không đọc được thì đếm và báo số lượng. Không xin quyền cao hơn.

### 5.4 Tính dung lượng lấy lại được

Tính trên **tập đang được chọn**, vì hai mục có thể dùng chung dữ liệu. Mỗi mục có hai con số:

- **At least (con số chính):** tổng `ATTR_CMNEXT_PRIVATESIZE` của các file. Hỏi con số này rất chậm, nên file mà macOS nói là không chia sẻ dữ liệu (`EF_MAY_SHARE_BLOCKS`) được tính bằng dung lượng đã cấp, nếu nó không có resource fork và ổ đĩa không có snapshot nào. macOS không báo khi chỉ resource fork được chia sẻ. Không chắc thì vẫn hỏi. File có hard link chỉ tính khi mọi link đều nằm trong tập chọn, và tính một lần. Dòng "Selected" chỉ cộng con số này.
- **Likely (chỉ hiện khi cao hơn đáng kể):** cộng thêm các nhóm clone nằm trọn trong tập chọn, tức số bản cùng `ATTR_CMNEXT_CLONEID` bằng `ATTR_CMNEXT_CLONE_REFCNT`, mỗi nhóm tính một lần. Con số này có thể sai theo cả hai chiều khi có bản clone đã bị sửa, xem bảng ở mục 1.

Trường hợp đặc biệt:

- **OS hoặc ổ đĩa không trả các thuộc tính này:** dùng dung lượng cấp phát, ghi nhãn "estimate", và không cộng vào "at least".
- **Có snapshot Time Machine:** "at least" vẫn dùng được, vì theo tài liệu `PRIVATESIZE` đã loại phần bị snapshot giữ. Không hiện "likely", và nhắc rằng phần còn lại chỉ trả về khi snapshot hết hạn. Trường hợp này chưa được thử.
- **Lệnh chỉ dọn một phần** (như `pnpm store prune`): không biết trước được, nên hiện "unknown until run" và không cộng vào tổng.

### 5.5 Xoá

1. Kiểm tra ứng dụng có đang chạy không, và có chương trình nào đang chạy từ trong thư mục cache không (như công cụ do `uvx` cài). Có thì bỏ qua.
2. Ghi vào log việc sắp làm (không ghi được thì không xoá). Sau đó kiểm tra lại toàn bộ chốt chặn, và đối chiếu mã ổ đĩa cùng inode với lúc quét. Khác thì bỏ qua mục đó.
3. Thực hiện:
   - `trash`: đưa **nội dung bên trong** thư mục cache vào Trash và giữ lại thư mục gốc. Với `--permanent` thì xoá thẳng và không theo symlink. Trước **mỗi** mục con, đối chiếu lại mã ổ đĩa và inode của thư mục cache, khác thì dừng. Mục con có ổ đĩa khác gắn bên trong thì để yên.
   - `command`: tìm chương trình trong `PATH`, hiện đường dẫn đầy đủ ở bước xác nhận, gọi trực tiếp không qua shell, có giới hạn thời gian. Các lệnh này luôn xoá thẳng, và giao diện phải ghi rõ điều đó. Nếu chương trình không được cài thì mục đó chuyển thành chỉ hiển thị.
4. Một mục lỗi không làm dừng các mục khác. Cuối cùng liệt kê mục nào xong, mục nào bị bỏ qua và lý do.
5. Báo dung lượng trống trước và sau, đặt cạnh con số dự đoán của những bước đã xong. Khi có mục vào Trash thì không báo số đo này, mà ghi rõ bao nhiêu đang nằm trong Trash và chỉ trả lại sau khi dọn Trash. Chỉ nhắc dọn Trash khi thật sự có thứ đã vào đó.
6. Ghi kết quả vào log. Log có dạng JSON theo dòng, nằm tại `~/Library/Logs/desilt/`: thời gian, luật, đường dẫn, hành động, dự đoán, kết quả.

## 6. Bộ luật đầu tiên

**Đã đối chiếu tài liệu chính thức,** và từng luật đã được thử xoá thật ngày 2026-12-26 trên máy dùng một lần của GitHub (macOS 26.7.3, chip Apple, [lần chạy](https://github.com/keibuii/desilt/actions/runs/51954337619)). `verified` của mỗi luật ghi phiên bản đã thử:

| Luật | Nhóm | Cách xoá | Căn cứ |
|---|---|---|---|
| uv | REBUILD | `uv cache clean` | [uv](https://docs.astral.sh/uv/concepts/cache/): không bao giờ tự sửa cache trực tiếp. Nếu `link-mode` là `symlink`, xoá sẽ làm hỏng các gói đã cài. `precheck` chặn khi thấy cấu hình này ở cấp người dùng hoặc biến môi trường. Cấu hình riêng trong từng dự án thì không thấy được, nên không xếp vào SAFE. |
| uv, chỉ phần không dùng | REBUILD | `uv cache prune` | [uv](https://docs.astral.sh/uv/concepts/cache/). Giữ lại các gói vẫn đang dùng. Không vào SAFE vì nó xoá cả môi trường của `uvx`, script và dự án mà uv đặt trong cache (gói cài thêm bằng tay vào đó sẽ mất), và xoá gói mà trong cache không còn gì trỏ tới: dự án dùng `link-mode = symlink` có thể vẫn cần. Cùng `precheck` với luật trên. |
| npm | SAFE | `npm cache clean --force` | [npm](https://docs.npmjs.com/cli/v11/commands/npm-cache) |
| pip | SAFE | `pip cache purge` | [pip](https://pip.pypa.io/en/stable/topics/caching/) |
| pnpm | REBUILD | `pnpm store prune` | [pnpm](https://pnpm.io/cli/store). Không vào SAFE vì dự án có liên kết vào kho này (global virtual store) phải chạy lại `pnpm install` nếu đã bị chuyển chỗ sau lần `pnpm install` gần nhất, hoặc nếu ổ đĩa chứa nó không được nối trong lúc dọn. Ngoài phần không còn gì dùng trong kho, lệnh này còn xoá danh sách các gói mà pnpm đã biết (`metadata*` trong `~/Library/Caches/pnpm`) và các phiên bản pnpm không được dùng kể từ lần dọn trước (`~/Library/pnpm/package-manager-store`). Khi cần, pnpm tải lại qua mạng. `precheck` chỉ cho qua pnpm 12.23 trở lên, lý do ở mục 11. |
| Cargo | SAFE | Trash, chỉ `registry/cache` và `registry/src` | [Cargo](https://doc.rust-lang.org/cargo/guide/cargo-home.html): có thể xoá bất kỳ phần nào của cache |
| Cargo Git | REBUILD | Trash, chỉ `git/db` và `git/checkouts` | [Cargo](https://doc.rust-lang.org/cargo/guide/cargo-home.html). Repo đã biến mất khỏi máy chủ thì không tải lại được. |
| Homebrew | SAFE | Trash, chỉ `downloads`, `api`, `api-source`, `bootsnap` | [Homebrew](https://github.com/Homebrew/brew/blob/main/Library/Homebrew/cmd/cleanup.rb). **Không dọn cả thư mục:** khi cài đè, Homebrew cất file có sẵn của người dùng vào `Backup` ở đó. |
| Gradle | REBUILD | Trash, chỉ `caches` và `wrapper/dists` | [Gradle](https://docs.gradle.org/current/userguide/directory_layout.html). Bị giữ lại khi có chương trình `java` đang chạy, vì Gradle chạy ngầm dưới tên đó. |
| Xcode DerivedData | REBUILD | Trash | [Apple](https://developer.apple.com/documentation/xcode-release-notes/xcode-26-release-notes). Log và kết quả test cũ sẽ mất. `Archives` không bị đụng tới. |
| Go build cache | SAFE | `go clean -cache` | [Go](https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching). Khi có dữ liệu fuzz thì chỉ hiển thị, vì lệnh này giữ phần đó lại. |
| Go module cache | REBUILD | `go clean -modcache` | [Go](https://go.dev/ref/mod#go-clean-modcache) |
| Playwright | REBUILD | Trash, chỉ các thư mục trình duyệt (`chromium-*`, `firefox-*`, `webkit-*`...) | [Playwright](https://playwright.dev/docs/browsers): cài lại bằng `npx playwright install`. **Không dọn cả thư mục `ms-playwright`:** các bản cũ của [Playwright MCP](https://raw.githubusercontent.com/microsoft/playwright-mcp/v0.0.40/README.md) lưu hồ sơ trình duyệt đã đăng nhập ngay trong đó (`mcp-{channel}-profile`). |
| Chrome, Edge, Brave | SAFE | Trash, chỉ phần trong `~/Library/Caches` | [Chromium](https://chromium.googlesource.com/chromium/src/+/main/docs/user_data_dir.md): trên macOS, cache nằm trong `~/Library/Caches`, tách khỏi hồ sơ trong `Application Support`. Trang này không nhắc tới Edge và Brave, nhưng cả hai được làm từ Chromium và tìm thư mục cache theo cùng một cách. Vì sao xoá được: quy định của Apple ở dòng Firefox. |
| Firefox | SAFE | Trash, chỉ `cache2` của từng hồ sơ trong `~/Library/Caches` | [Apple](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemOverview/FileSystemOverview.html): ứng dụng phải tạo lại được nội dung trong Caches |

**Go** được chạy với cấu hình riêng của người dùng đã tắt (`GOENV=off`, `GOFLAGS=-n=false`), để một cờ như `-modcache` đặt sẵn ở đó không khiến lệnh dọn xoá nhiều hơn phần đã hiện. Hệ quả: cache được chuyển chỗ bằng `go env -w` thì tool không thấy.

**Ứng viên cho đợt sau,** đã có nguồn: pyright-python, Bun, node-gyp, Cypress, Puppeteer, CocoaPods, SwiftPM, Yarn 1. Những chỗ không nên dọn và lý do: [nghiên cứu luật mới](2026-12-26-rule-research.md).

Hồ sơ trình duyệt (bookmark, mật khẩu, cookie, extension) nằm trong `Application Support` và luôn bị chốt chặn từ chối.

## 7. Kiểm thử và tiêu chí đạt

- **Mỗi luật có một thư mục home giả** gồm file phải bị xoá và file phải còn nguyên. Ví dụ với pnpm: `~/Library/pnpm/global` và `bin` phải còn. Luật thiếu bộ thử thì CI không cho qua. Luật kiểu `command` được thử bằng chương trình giả để kiểm tra tham số.
- **Chốt chặn** được thử với đường dẫn sinh ngẫu nhiên, symlink, `..`, chữ hoa thường và Unicode.
- **Dung lượng** được thử trên một ổ APFS ảo tạo riêng cho test, gồm clone, clone đã sửa và hard link. Snapshot không tạo tự động được vì cần quyền hệ thống, nên phải thử tay. Hai điều kiện: dung lượng thật không bao giờ thấp hơn "at least" quá 4 MB, trong mọi tình huống; và khi không có bản clone đã sửa, "likely" lệch tối đa 1% hoặc 4 MB, lấy số lớn hơn.
- Test không bao giờ chạy trên home thật. Mọi lần thử xoá thật chạy trên máy ảo dùng một lần của GitHub Actions, không chạy trên máy của người phát triển.

Bản 1 đạt khi:
1. Toàn bộ test trên qua, không mất file nào trong nhóm phải còn nguyên.
2. `scan` xong trong 15 giây trên máy đã đo ở mục 1.
3. Dùng tối đa 150 MB RAM khi quét, và binary tối đa 10 MB.

## 8. Thứ tự làm

1. **Lõi và `scan`** trên macOS. Chỉ đọc nên dùng thử được ngay mà không có rủi ro.
2. **`clean`** với chốt chặn, Trash, lệnh chính chủ và log.
3. **Phát hành trên GitHub:** README tiếng Anh và tiếng Việt, hướng dẫn viết luật, CI, bản cài qua Homebrew và `cargo install`.
4. **Windows:** cùng lõi và định dạng luật, thêm luật riêng, Recycle Bin, không đi theo junction, hard link. Phần hệ thống chỉ dùng lệnh của Microsoft. Cần một máy Windows thật để thử trước khi phát hành. Có tài liệu thiết kế riêng.
5. **Sau đó, cân nhắc từng mục:** chỉ quét lại chỗ thay đổi (FSEvents, USN Journal), Docker, giao diện đồ hoạ.

Kế hoạch triển khai kế tiếp chỉ gồm bước 1 đến 3.

## 9. Các lựa chọn đã chốt cùng bản thiết kế

- Giấy phép được chọn khi phát hành. **Mọi thư viện đều phải là mã nguồn mở**, kiểm tra tự động trong CI.
- Giao diện CLI bằng **tiếng Anh**, vì phát hành trên GitHub. README có thêm bản tiếng Việt.
- Mặc định **đưa vào Trash**. An toàn hơn, đổi lại phải dọn Trash mới có thêm dung lượng.
- **Chưa làm quét lại nhanh** ở bản 1, vì chưa đo được lợi ích và dễ báo số cũ.
- Bản 1 **chưa gồm** Docker.
- Con số chính là **mức tối thiểu chắc chắn**, nên đôi khi thấp hơn thực tế.
- **uv không được chọn sẵn**, dù đây có thể là mục lớn nhất trên máy lập trình viên.
- Phát hành qua **Homebrew tap và `cargo install`**, chưa mua tài khoản Apple Developer để ký binary. Tải binary trực tiếp từ trình duyệt vì thế chưa được hỗ trợ.

**Bạn cần chốt trước bước 3:** tài khoản GitHub để phát hành.

## 10. Để người triển khai quyết định

Thư viện CLI và chọn mục, số luồng, cách nhận biết ứng dụng đang chạy, tên gói Rust, mã thoát, cấu trúc JSON, thời gian chờ của lệnh, phiên bản macOS tối thiểu (miễn là có đường lui "estimate" ở mục 5.4).

## 11. Rủi ro

- **Ứng dụng đổi vị trí hoặc ý nghĩa thư mục.** Mỗi luật có nguồn và bộ thử, và thứ không khớp thì không bị xoá.
- **Thuộc tính clone mới chỉ được thử trên macOS 26.7.3 và 27.3.** Có đường lui "estimate".
- **`sandbox-exec` bị Apple đánh dấu là lỗi thời**, dù vẫn còn trên macOS 27.3. Nếu nó mất đi, các mục của `uv`, `npm`, `pip3`, `pnpm`, `go` sẽ bị giữ lại kèm lý do, chứ tool không chạy chúng ngoài sandbox.
- **Chỉ hỗ trợ pnpm 12.23 trở lên.** Trước bản đó, `pnpm store prune` còn xoá cả thứ mà dự án đang dùng. Changelog của pnpm ghi các lỗi này được sửa ở 12.16.0, 12.18.0, 12.19.0, và lỗi cuối cùng ở [12.23.0](https://github.com/pnpm/pnpm/releases/tag/v12.23.0). Vì vậy `precheck` hỏi `pnpm --version`, và mục này bị giữ lại khi bản đang cài cũ hơn hoặc không hỏi được. Từ pnpm 11 trở xuống còn một lý do nữa: chúng phải ghi một file tạm rồi mới cho biết vị trí store, mà sandbox không cho ghi.
- **Không tool nào an toàn tuyệt đối.** README phải nói rõ điều này và khuyên có bản sao lưu.
