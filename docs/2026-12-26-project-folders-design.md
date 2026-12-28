# Thiết kế: dọn thư mục build trong dự án

Bổ sung cho [thiết kế desilt](2026-12-26-desilt-design.md). **Trạng thái:** đã làm xong ngày 2026-12-27. Cách làm: [kế hoạch](2026-12-27-project-folders-plan.md). Từ ngày 2026-12-28, thư mục được gõ thẳng (`desilt clean ~/code`). `--projects` trong tài liệu này là cách viết cũ, vẫn chạy.

## 1. Làm gì và vì sao

Các luật về cache chỉ dọn phần dùng chung của máy. Với lập trình viên, phần lớn dung lượng thường nằm ở chỗ khác: `target` của Cargo, `node_modules`, `.venv` trong từng dự án, kể cả những dự án đã lâu không mở.

Phần này tìm các thư mục đó trong **thư mục mà người dùng chỉ định**, cho biết thật sự lấy lại được bao nhiêu, và đưa những cái được chọn vào Thùng rác.

**Khó hơn dọn cache ở một điểm:** cache nằm ở đường dẫn cố định, còn ở đây chỉ có cái tên, mà tên thì không đủ tin. `target` là tên mà Cargo, Maven và sbt cùng dùng, và ai cũng có thể đặt cho một thư mục chứa dữ liệu của mình. Vì vậy một thư mục chỉ được dọn khi có đủ bằng chứng nó do công cụ tạo ra và tạo lại được.

**Coi là thất bại dù chạy được:**

- Đưa vào Thùng rác một file mà không lệnh nào tạo lại được, và không nói trước.
- Báo dung lượng cao hơn thực tế. pnpm và uv dùng chung dữ liệu giữa dự án và kho, nên chỗ này rất dễ sai.
- Chạy code của dự án chỉ để tìm hoặc để dọn.

## 2. Các hướng đã cân nhắc

| Hướng | Được | Mất |
|---|---|---|
| **A. Luật có bằng chứng, cộng với hỏi Git** (chọn) | Không chạy code của dự án. Mọi trường hợp đều thử được. Dùng lại chốt chặn, cách đo và nhật ký đang có | Thư mục đặt tên khác mặc định thì không thấy |
| B. Gọi lệnh dọn của từng công cụ (`cargo clean`, `mvn clean`, `sbt clean`) | Đúng ý công cụ nhất | Maven và sbt nạp plugin và file build của dự án, tức là chạy code lạ và có thể tải từ mạng. npm không có lệnh này. Không qua Thùng rác |
| C. Chỉ so tên thư mục | Làm nhanh nhất, nhận được nhiều loại | Xoá nhầm thư mục trùng tên |

## 3. Người dùng thấy gì

```
$ desilt scan --projects ~/code

IN YOUR PROJECTS                 at least   last changed
  [ ] engine/target              4.1 GB     3 days ago
  [ ] parser/target              1.2 GB     skipped: it also holds `samples`, which desilt does not know as something Cargo makes
  [ ] shop/node_modules          612 MB     8 months ago
  [ ] old-tool/node_modules      310 MB     skipped: Git does not ignore everything in it
  [ ] shop/.next                 240 MB     8 months ago
  [ ] api/.venv                  95 MB      skipped: nothing here says which packages to install again

Nothing is selected for you.     Next: desilt clean --projects ~/code
```

Các con số và tên trên là ví dụ.

| Lệnh | Hành vi |
|---|---|
| `scan --projects <thư mục>` | Chỉ xem thư mục build trong đó, không quét cache của máy. Viết được nhiều lần để xem nhiều thư mục. Có `--json` |
| `clean --projects <thư mục>` | Cho chọn, hiện kế hoạch, hỏi, rồi dọn. **Không chọn sẵn mục nào** |
| `... --dry-run` | Hiện kế hoạch cho **mọi mục chọn được**, vì không có mục nào chọn sẵn để hiện |
| `... --only cargo-target` | Chỉ hiện loại này để chọn. Khác với luật cache, nó không tự chọn thay |
| `... --only cargo-target --yes` | Dọn mọi mục loại này mà không hỏi. `--yes` mà không có `--only` thì không dọn gì |
| `explain cargo-target` | Như với các luật khác |

- Muốn dọn đúng một dự án thì chỉ định thư mục của dự án đó.
- Kế hoạch gom theo luật. Cái giá phải trả nói một lần cho mọi thư mục của luật, rồi từng thư mục có đường dẫn, dung lượng, lệnh tạo lại, và `not in Git` nếu có. Nhắc lại ở từng thư mục thì các đường dẫn chìm mất, mà đây là màn hình cuối trước khi xoá.
- Mục lớn nhất xếp trước. Mục bị giữ lại vẫn hiện, kèm lý do, nhưng không làm mã thoát thành `3`: trong một thư mục nhiều dự án thì gần như lúc nào cũng có. Mã `3` chỉ dành cho mục đã chọn mà không dọn được.
- `last changed` là lần gần nhất một file hoặc thư mục bên trong bị sửa, tức lần build hoặc cài gần nhất. Tính cả thư mục, vì pnpm và uv chép file kèm thời gian cũ từ kho của chúng. Đó không phải lần dùng gần nhất, nên chỉ để người dùng tham khảo, không phải lý do để tool tự chọn.
- Thư mục được chỉ định phải nằm trong home, và không được là chính home. Documents, Desktop, iCloud Drive và các thư mục được bảo vệ khác vẫn bị từ chối như README đã hứa, kèm câu nói rõ vì sao. Dự án để trong đó thì bản này chưa dọn được.

## 4. Bằng chứng

Một thư mục được đề nghị dọn khi qua **đủ** các bước sau. Thiếu một bước thì mục đó bị giữ lại, trừ bước đầu: sai ở đó thì nó không phải thứ tool này tìm, nên không hiện.

```mermaid
flowchart TD
    name["Tên đúng, và cạnh nó có file<br/>cấu hình của công cụ?"] -->|không| ignore["Không hiện"]
    name -->|có| mark["Bên trong có dấu của công cụ,<br/>và không có gì lạ?"]
    mark -->|đúng| again["Có ghi lại cần cài gì để tạo lại,<br/>và chỉ một công cụ có thể đã cài?"]
    again -->|có| git["Git bỏ qua mọi thứ trong đó?<br/>(không dùng Git thì qua)"]
    git -->|đúng| use["Không có chương trình<br/>nào đang dùng?"]
    use -->|đúng| ok["Cho chọn"]
    mark -->|sai| hold["Giữ lại, nói lý do"]
    again -->|không| hold
    git -->|sai, hoặc không hỏi được| hold
    use -->|sai| hold
```

### 4.1 Sáu luật đợt đầu

| Id | Thư mục | File ở cạnh | Dấu ở trong (một trong các) | Để tạo lại | Căn cứ |
|---|---|---|---|---|---|
| `node-modules` | `node_modules` | `package.json` | không cần: tên này do Node đặt ra | lockfile **ở ngay cạnh** | [npm](https://docs.npmjs.com/cli/v11/commands/npm-ci): `npm ci` tự xoá `node_modules` rồi cài lại, và bắt buộc có lockfile. [pnpm](https://pnpm.io/cli/install), [Yarn](https://classic.yarnpkg.com/lang/en/docs/cli/install/), [Bun](https://bun.com/docs/pm/lockfile) và [Deno](https://docs.deno.com/runtime/reference/cli/ci/) cũng cài đúng theo lockfile |
| `cargo-target` | `target` | `Cargo.toml` | `CACHEDIR.TAG`, `.rustc_info.json` | không cần thêm | [Cargo](https://doc.rust-lang.org/cargo/commands/cargo-clean.html): `cargo clean` xoá cả thư mục này |
| `python-venv` | `.venv`, `venv` | không cần | `pyvenv.cfg` | lockfile (`uv.lock`, `poetry.lock`, `pdm.lock`, `Pipfile.lock`) hoặc `requirements.txt` ở ngay cạnh | [Python](https://docs.python.org/3/library/venv.html): môi trường ảo là thứ bỏ đi được, miễn là có cách tạo lại |
| `next-build` | `.next` | `package.json`, và `app`, `pages` hoặc `src` | `BUILD_ID`, `cache`, `dev` | không cần thêm | [Next.js](https://nextjs.org/docs/app/api-reference/config/next-config-js/distDir): Next.js giữ quyền với thư mục này và có lúc tự xoá nội dung |
| `maven-target` | `target` | `pom.xml` | `classes`, `test-classes`, `maven-status`, `maven-archiver` | không cần thêm | [Maven](https://maven.apache.org/plugins/maven-clean-plugin/): `mvn clean` xoá thư mục này |
| `sbt-target` | `target` | `build.sbt`, hoặc `build.properties` với `project/target` | `streams`, `config-classes` | không cần thêm | [sbt](https://www.scala-sbt.org/1.x/docs/Running.html): `clean` xoá mọi file được tạo ra trong `target` |

- **Vì sao lockfile phải ở ngay cạnh:** lockfile ở thư mục cha chưa chắc ghi cho thư mục con này. Một `package-lock.json` để quên ở `~/code` sẽ thành "bằng chứng" cho mọi dự án bên dưới. Hệ quả: trong monorepo chỉ `node_modules` ở gốc được dọn. Các `node_modules` con bị giữ lại, và được gom thành một dòng đếm để danh sách không dài.
- **Lockfile phải của đúng công cụ đã cài.** Trong một dự án có thể còn lockfile cũ của công cụ khác. Vì vậy ngoài lockfile ở cạnh, bên trong `node_modules` phải có dấu của công cụ đó: `.package-lock.json` (npm từ bản 7), `.modules.yaml` (pnpm), `.yarn-integrity` (Yarn 1), `.yarn-state.yml` (Yarn bản mới), thư mục `.deno/` (Deno). Tài liệu của Bun chỉ nói tới một dấu, là [`.bun/`](https://bun.com/docs/pm/isolated-installs), và nó chỉ có khi cài theo kiểu tách riêng (isolated installs): kiểu này là mặc định cho workspace mới và có thể bật ở dự án khác, còn lại thì không có dấu nào. Vì vậy cách tạo lại bằng Bun không đòi dấu, nhưng chỉ tính khi bên trong **không có dấu của công cụ nào khác** và ở cạnh không có lockfile của công cụ nào khác. Có lockfile mà không có dấu hợp với nó thì thư mục bị giữ, với câu nói rõ điều đó.
- **Nhiều công cụ cùng có thể đã cài thì giữ lại.** pnpm và Bun để nguyên dấu của công cụ dùng trước đó. Sau khi đổi từ npm sang pnpm, có thể có đủ hai lockfile và hai dấu, và khi đã thêm một gói thì `npm ci` chạy lỗi (đã thấy trên máy dùng một lần). Vì vậy, trong các cách có file ở cạnh và tạo ra đúng thư mục này, cách có dấu được coi là có thể khi dấu đó ở trong, cách không có dấu thì luôn luôn. Khi có một cách không có dấu thì mọi cách có file ở cạnh đều được tính, vì chẳng có gì ở trong nói cho nó: npm 6 chẳng hạn cũng không để lại dấu. Nếu các cách được tính có từ hai lệnh khác nhau trở lên thì thư mục bị giữ (`SeveralRecords`), kể cả khi có cách chưa được thử. Hai lockfile cùng một lệnh (`package-lock.json` với `npm-shrinkwrap.json`, `bun.lock` với `bun.lockb`) thì không sao. Điều này đúng với mọi luật có nhiều cách, nên `.venv` có cả `uv.lock` và `requirements.txt` ở cạnh cũng bị giữ. Với việc nghi ngờ này thì tên viết hoa viết thường khác đi, hay là thư mục hoặc liên kết, cũng được tính.
- **Lockfile ở phía trên chỉ gây nghi ngờ, không bao giờ là bằng chứng.** Một gói từng dùng npm có thể đã trở thành một phần của workspace pnpm: lockfile và dấu của npm còn đó, còn pnpm chỉ đặt lockfile và dấu ở gốc. Vì vậy tool xem các thư mục từ trên dự án tới gốc của repo Git, kể cả gốc. Ở đó có file của một cách tạo ra đúng thư mục này bằng lệnh khác với lệnh sắp đề nghị thì thư mục cũng bị giữ với lý do `SeveralRecords`, không cần biết có dấu nào. Cùng một lệnh (npm trong workspace của npm) thì không sao. Không đọc được một thư mục phía trên thì cũng giữ. `yarn.lock` là file của cả hai cách dùng Yarn, nên một gói có `yarn.lock` riêng nằm dưới một `yarn.lock` khác bị giữ. Ngoài Git thì không có gì cho biết dự án kết thúc ở đâu, nên không tìm. Câu hỏi này được hỏi lúc quét và hỏi lại ngay trước khi xoá.
- **Lệnh tạo lại phải tạo ra đúng thư mục đó.** `uv sync` tạo `.venv`, không tạo `venv`, nên `uv.lock` chỉ là bằng chứng cho `.venv`. `requirements.txt` không tự tạo môi trường, nên lệnh có hai bước và ghi rõ tên thư mục. Poetry và Pipenv theo mặc định đặt môi trường ở chỗ khác, nên lệnh của hai cách này phải kèm thiết lập đặt nó vào `.venv`, và chỉ tính cho `.venv`. PDM thì theo mặc định tạo `.venv` ngay trong dự án.
- **Vì sao chỉ có `pyproject.toml` là chưa đủ:** file đó có thể chỉ chứa cấu hình của công cụ khác, không ghi gói nào. `requirements.txt` thì được chấp nhận, nhưng nó có thể không ghi phiên bản, nên `cost` nói rõ bản cài lại có thể khác.

Tất cả thuộc nhóm REBUILD.

**Thử riêng từng công cụ.** `node_modules` do npm, pnpm, Yarn, Bun hay Deno tạo ra là năm chuyện khác nhau, nên thử với npm không mở khoá cho Yarn. Mỗi cách tạo lại (mỗi loại lockfile) có `source` và `verified` riêng, và bắt đầu là `pending`. Cách chưa được thử thì mục đó bị giữ với câu "chưa được thử". Đã thử: npm (`package-lock.json` và `npm-shrinkwrap.json`), pnpm, Yarn (bản 1 và bản 4), Bun (`bun.lock`), `uv.lock`, và `requirements.txt` cho cả `.venv` lẫn `venv`. Còn `pending`: `bun.lockb`, `deno.lock`, `poetry.lock`, `pdm.lock` và `Pipfile.lock`. Chúng được nhận ra để không đề nghị nhầm lệnh của công cụ khác, nhưng không dọn được.

**Mỗi luật phải nói trước phần không quay lại:**

- `cargo-target`: chương trình đã build nằm trong đó, ví dụ `target/release/<tên>`. Ai đang chạy nó từ đó thì phải build lại.
- `node-modules`: sửa đổi làm bằng tay trong gói đã cài, gói được nối vào (`npm link`) hoặc cài mà không ghi lại, code mà một công cụ sinh thêm vào trong gói, và mọi thứ của riêng người dùng trong thư mục. `npm ci` còn cần đúng các cờ đã dùng khi tạo lockfile.
- `next-build`: bản build đang dùng để chạy thử. Phải `next build` lại, sau khi đã cài các gói của dự án. Trang và dữ liệu mà ứng dụng tự lưu lại trong lúc chạy cũng ở đó ([Next.js](https://nextjs.org/docs/app/guides/self-hosting)), và không quay lại như cũ.
- `python-venv`: gói cài thêm bằng tay mà không ghi vào file nào, gói chỉ ghi ở file khác, và các phần tuỳ chọn mà lệnh tạo lại không cài.
- `maven-target`, `sbt-target`: báo cáo test và lịch sử gõ lệnh cũ.

### 4.2 Không có gì lạ bên trong

Dấu của công cụ cho biết ai tạo ra thư mục, nhưng không cho biết mọi thứ trong đó đều do công cụ tạo ra. Người ta vẫn để dữ liệu mẫu, database thử hay số đo cũ trong `target`. Git không phát hiện được, vì cả thư mục đang bị bỏ qua.

Vì vậy với `cargo-target`, `python-venv`, `maven-target` và `sbt-target`, tool xem các mục **ở tầng đầu**. Có mục nào không nhận ra là của công cụ thì giữ cả thư mục lại, và nói tên mục đó. (Từ ngày 2026-12-28, `cargo-target` có thêm cách [chỉ dọn phần chắc chắn của Cargo](2026-12-28-parts-of-target-design.md).) Người dùng chuyển nó đi chỗ khác, hoặc tự dọn bằng lệnh của công cụ.

- Mỗi luật có danh sách các tên quen thuộc. Tên thay đổi theo dự án thì nhận bằng dấu: ví dụ thư mục của một profile Cargo tự đặt có `.cargo-lock` bên trong, và thư mục của một nền tảng có `CACHEDIR.TAG` (đã xem với Cargo 1.100).
- Công cụ bên thứ ba ghi vào `target` (như số đo mốc của `criterion`) được coi là lạ. Thà giữ nhầm còn hơn xoá nhầm. Danh sách sẽ dài thêm khi có bằng chứng.
- **Maven:** file `.jar`, `.war` và thư mục giải nén của chúng mang tên riêng của từng dự án, và không có cách chắc chắn để biết một file `.jar` là do chính dự án này tạo ra. Chúng không có trong danh sách, nên dự án đã đóng gói bị giữ lại.
- **sbt:** thư mục `scala-2.13` mang tên theo phiên bản, nên được nhận ra bằng thứ sbt đặt ở trong nó (`zinc`, hoặc `sbt-1.0` với `project/target`), không phải bằng tên. Ai cũng có thể tự đặt một thư mục `scala-notes`. Danh sách theo sbt 1. sbt 2 ghi kết quả của dự án vào `target/out`, một tên quá chung, nên `target` đó bị giữ lại. Còn trong `project/target`, sbt 2 chỉ dùng những tên mà sbt 1 cũng có, nên thư mục này vẫn chọn được.
- **Môi trường ảo Python:** `src` có thể là bản sao Git mà người dùng đã sửa, còn `etc` và `man` do gói cài vào nhưng cũng là chỗ người dùng để file riêng. Không tên nào trong số này có trong danh sách. Với `share`, chỉ trang hướng dẫn được chấp nhận: luật ghi `share/man/`, nghĩa là trong `share` phải có `man` và không được có gì khác. Có thêm thứ khác, ví dụ `share/jupyter` là chỗ người dùng tự thêm kernel, thì giữ cả môi trường và nói tên mục lạ đầu tiên theo thứ tự chữ cái. `share` rỗng cũng bị giữ, vì không có gì cho biết ai tạo ra nó. Đã xem trên máy GitHub (2026-12-27): matplotlib, PyTorch và IPython chỉ đặt `share/man/man1`, còn JupyterLab đặt thêm `share/jupyter`, `share/icons`, `share/applications` và `etc/jupyter`.
- `node_modules` không xét, vì mọi tên gói đều hợp lệ. `.next` không xét, vì chính Next.js nói sẽ tự xoá nội dung ở đó.
- File lạ nằm sâu hơn tầng đầu thì tool không thấy. Đây là giới hạn đã biết, và là một lý do để đi qua Thùng rác.

### 4.3 Hỏi Git

Chỉ hỏi khi thư mục nằm trong một repo Git, và chỉ một điều: **Git có thấy file nào trong đó không?** Cần ba câu lệnh, và câu thứ tư khi danh sách trống. Câu nào cũng chạy ở thư mục của repo và bắt đầu bằng `git --literal-pathspecs -c core.fsmonitor=false`:

```bash
# 1. Repo có làm việc ngay trong thư mục của nó không?
rev-parse --is-inside-work-tree --show-prefix
# 2. Có file nào chưa commit mà cũng không bị bỏ qua?
-c sparse.expectFilesOutsideOfPatterns=true ls-files -z --others --exclude-standard --directory --no-empty-directory -- <các thư mục>
# 3. Mọi file Git đang theo dõi trong repo.
-c sparse.expectFilesOutsideOfPatterns=true ls-files -z --cached --stage --sparse
# 4. Chỉ khi danh sách trên trống: repo đã có commit nào chưa?
for-each-ref --include-root-refs --count=1
```

Chỉ được dọn khi câu 1 trả lời đúng `true` và một dòng trống, câu 2 không in ra gì, danh sách của câu 3 không có gì nằm trong thư mục, và nếu danh sách đó trống thì câu 4 cũng không in ra gì. Còn lại thì giữ, vì có thể dự án cố ý để nó như vậy. Git không có trên máy, quá cũ, báo lỗi, hoặc không trả lời kịp thì cũng giữ lại.

Mọi thư mục trong cùng một repo được hỏi chung một lần. Câu trả lời gộp không sạch thì hỏi lại từng thư mục, để chỉ giữ đúng thư mục có lỗi. Riêng khi Git không trả lời kịp thì không hỏi lại, và cả nhóm bị giữ.

- **Câu 1:** cấu hình `core.worktree` có thể cho repo làm việc ở một thư mục khác. Khi đó đường dẫn trong câu 3 không tính từ thư mục của repo nữa.
- **Câu 3, tool tự so đường dẫn:** Git so từng byte, còn ổ đĩa của Mac thì không. Dự án đổi tên `Apps` thành `apps` rồi người dùng `git pull`: trên đĩa vẫn là `Apps`, danh sách của Git ghi `apps`, và hỏi Git về `Apps/web/dist` thì nó trả lời là không có gì, dù trong đó có file đã commit đang sửa dở. Vì thế tool bỏ qua khác biệt hoa thường, và coi mọi tên có chữ ngoài ASCII là như nhau: nhầm thì nhầm về phía giữ lại.
- **Mục nằm phía trên thư mục:** mục của submodule cũng tính là thấy, vì Git không nhìn vào bên trong. `--sparse` làm cho thư mục nằm ngoài sparse checkout hiện ra thành một mục như vậy.
- **Git có viết gì vào luồng báo lỗi thì không tính là đã trả lời,** dù nó báo thành công. Khi thiếu dữ liệu, Git bỏ bớt danh sách, hoặc bỏ qua một thư mục không mở được, và chỉ nói điều đó ở luồng báo lỗi. Riêng khi câu 2 đã in ra tên file thì vẫn là thấy.
- **Câu 4:** mất file `.git/index` thì danh sách trống dù repo có file đã commit. Repo vừa tạo, chưa commit gì, thì danh sách trống là đúng. `--include-root-refs` tính cả `HEAD`, cho repo không có nhánh nào.

Không dùng `git check-ignore`: `venv` từ Python 3.13 đặt file `.gitignore` ở **bên trong** môi trường, và lệnh đó khi ấy trả lời "không bị bỏ qua".

Git chạy trong cùng sandbox với các công cụ khác (cấm ghi, cấm mạng). `/usr/bin/git` của Apple chỉ chuyển tiếp tới Git thật, và có thể tự viết một dòng báo lỗi khi không được ghi cache của nó. Vì vậy tool chạy thẳng Git trong thư mục mà `xcode-select -p` chỉ ra. `--literal-pathspecs` giữ cho tên thư mục có `*` hay `[` không bị hiểu là mẫu. Tham số `core.fsmonitor=false` là bắt buộc: không có nó, [cấu hình của một repo lạ](https://git-scm.com/docs/git-config) có thể khiến Git chạy một chương trình bất kỳ.

Dự án không dùng Git thì vẫn được dọn, vì các bằng chứng khác vẫn phải đủ. Dòng của nó ghi thêm `not in Git`.

### 4.4 Đang được dùng

Giữ lại nếu có một trong hai điều, hoặc khi không xem được những chương trình nào đang chạy (`UseUnknown`):

- Một chương trình chạy từ trong thư mục đó, hoặc có tham số trỏ vào đó. Điều này đúng với mọi chương trình của người dùng này, không cần luật nêu tên. Đường dẫn tương đối, như trong `app/.venv/bin/python` hay `python3 -m http.server -d target/doc`, được tính từ thư mục hiện hành của chương trình.
- Một chương trình mà luật nêu tên (`cargo`, `rustc`, `rust-analyzer`, `node`, `java`, `python3`...) đang làm việc trong dự án đó, tức là thư mục hiện hành của nó nằm trong dự án, hoặc một tham số của nó trỏ vào dự án: `node app/server.js` gọi từ thư mục bao quanh vẫn dùng `app/node_modules`. Terminal đang mở ở đó thì không tính.

Hai phép kiểm tra hiểu tham số theo cùng một cách. Một tham số trỏ vào thư mục khi nó chứa đường dẫn đầy đủ của thư mục đó, hoặc khi một phần của nó dẫn tới đó từ thư mục hiện hành: cả tham số nếu nó không bắt đầu bằng `-`, phần sau dấu `=` đầu tiên, và từng đoạn giữa các dấu `:` như trong class path. Còn lại những trường hợp không thấy được: chương trình đã đổi thư mục hiện hành từ khi được gọi, đã ghi đè lên tham số của mình, có đường dẫn tương đối viết liền với một tuỳ chọn (`-dtarget/doc`), có đường dẫn đi qua liên kết, chỉ mở một file trong thư mục đó, hoặc chạy trong container hay máy ảo.

**"Dự án" ở đây** là gốc của repo Git chứa thư mục đó. Không dùng Git thì là thư mục cha trực tiếp, riêng `project/target` của sbt thì là thư mục chứa `project`, vì sbt chạy ở đó. Nhờ vậy, dev server chạy từ gốc monorepo vẫn giữ được `apps/shop/.next`.

Khác với luật cache, chương trình đang chạy ở dự án **khác** không giữ mục này lại. Nếu không, chỉ cần mở trình soạn thảo là không dọn được gì.

## 5. Cách hoạt động

- **Tìm.** Đi từ thư mục được chỉ định, song song như phần quét cache. Không đi theo liên kết, không sang ổ đĩa khác, không vào `.git`, và không đi sâu vào một thư mục đã nhận ra (`node_modules` nằm trong `node_modules` thuộc về cái ngoài cùng).
- **Luật vẫn là dữ liệu.** File luật ghi: tên thư mục, file ở cạnh, dấu ở trong, các tên quen thuộc ở tầng đầu, và các cách tạo lại. Build thất bại nếu thiếu trường. Luật không tự mở rộng được nơi tìm: nơi tìm chỉ đến từ dòng lệnh.
- **Chốt chặn.** Chỉ dọn thư mục nằm dưới nơi người dùng chỉ định **và** có đủ bằng chứng. Các điều kiện của cache cũng áp dụng: trong home, không thuộc danh sách bảo vệ, không qua liên kết, cùng ổ đĩa, đúng chủ sở hữu.
- **Hệ quản lý phiên bản ở bên trong.** Bên trong có `.git`, một bare repo, hay một thư mục `.svn`, `.hg`, `.jj` thì giữ lại, vì đó là repo hay bản checkout của ai đó. Còn file nào của dự án đã commit thì chỉ hỏi Git: dự án dùng hệ khác được coi như không dùng Git.
- **Chọn theo thư mục, không theo luật,** vì một luật có thể tìm thấy nhiều thư mục.
- **Quyết định vẫn nằm trong `core`.** `platform` chỉ đọc bằng chứng và trả về, `core` xét. `scan` và `--dry-run` vẫn không có đường tới phần xoá.
- **Đo.** Dùng đúng cách tính "at least" của cache. `node_modules` của pnpm có thể chỉ lấy lại được rất ít dù trông rất lớn, và con số phải nói đúng điều đó.
- **Xoá.** Cả thư mục vào Thùng rác thành **một** mục, không phải từng file con như với cache, để kéo ngược ra được. Nhiều thư mục trùng tên nhau ở đó, nên nhật ký ghi mỗi cái nằm ở đâu (`moved_to`), nếu macOS có nói. `--permanent` thì xoá thẳng. Không chạy lệnh nào của công cụ.
- **Ngay trước khi xoá,** đọc lại toàn bộ bằng chứng: file ở cạnh, dấu, mục lạ, lockfile ở cạnh và ở phía trên, repo ở bên trong, Git, chương trình đang chạy, thư mục vẫn là thư mục đã quét, và lệnh tạo lại vẫn là lệnh mà kế hoạch đã hiện (`WayBackChanged`). Khác đi thì bỏ qua. Nhật ký ghi trước khi xoá.

## 6. Không làm trong đợt này

- **`dist`, `build`, `out`:** không công cụ nào giữ riêng các tên này, và nhiều dự án commit chúng.
- `__pycache__`, `.turbo`, `.gradle`, `Pods`, `vendor`: để đợt sau.
- Dọn một phần `target`, ví dụ chỉ `incremental`. Cargo nói cách sắp xếp bên trong là chuyện nội bộ và có thể đổi.
- Tự chọn mục cũ, quét cả ổ đĩa, ghi nhớ thư mục dự án vào file cấu hình.
- Thư mục build được chuyển chỗ khác bằng cấu hình (`CARGO_TARGET_DIR`, `distDir`).

## 7. Kiểm thử và tiêu chí đạt

- Mỗi bước ở mục 4 có test cho trường hợp **bị giữ lại**, và một test cho thấy thiếu đúng một bằng chứng là đủ để giữ.
- Mỗi luật có `fixture.toml`: dự án mẫu với thứ phải mất và thứ phải còn, gồm một thư mục trùng tên nhưng không phải của công cụ.
- **Thử xoá thật trên máy dùng một lần của GitHub**, như 17 luật đầu. Với mỗi luật, và mỗi loại lockfile được mở khoá: tạo dự án thật, build hoặc cài, dọn, so tên và nội dung mọi file còn lại của dự án, rồi build hoặc cài lại và chạy được. Đường Thùng rác được thử với cả sáu luật.
- Thử thêm các ca phải bị giữ: có file đã commit bên trong, Git không bỏ qua, có thư mục lạ trong `target`, lockfile chỉ có ở thư mục cha, đang chạy dev server, repo có `core.fsmonitor` trỏ tới một chương trình (chương trình đó không được chạy).
- `node_modules` do pnpm tạo: dung lượng trống tăng không ít hơn "at least" quá 4 MB.

## 8. Rủi ro

- **Lockfile có nhưng không đủ.** Gói có thể đã bị gỡ khỏi máy chủ, hoặc cần đăng nhập vào kho riêng. `cost` nói điều này, và Thùng rác cho phép lấy lại.
- **Mã nguồn không còn đủ để build lại,** ví dụ một bản sao chỉ có `Cargo.toml` và `target`. Tool không kiểm tra được điều đó.
- **`target` là nơi duy nhất giữ một bản build cũ.** Tool không biết được điều đó, nên `cost` nói trước và không bao giờ chọn sẵn.
- **Thùng rác không trả lại dung lượng ngay.** Như với cache, kết quả nói rõ phải dọn Thùng rác thì mới có chỗ trống.
