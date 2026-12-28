# Luồng gọi hàm

Tài liệu này nói hàm nào gọi hàm nào, và quy tắc để luồng gọi luôn dễ đọc. Các phần của mã xem ở [architecture.md](architecture.md).

## Năm tầng

```mermaid
flowchart TD
    main["<b>1. main</b><br/>nối các phần lại"]
    command["<b>2. command</b> (cli/commands)<br/>một lệnh của người dùng"]
    usecase["<b>3. use case</b> (core)<br/>survey, plan::build, execute"]
    step["<b>4. bước</b> (core, hàm private)<br/>một việc nhỏ, có tên rõ"]
    port["<b>5. cổng</b> (platform)<br/>chạm vào hệ điều hành"]
    main --> command --> usecase --> step --> port
```

Lời gọi chỉ đi xuống. Kết quả đi lên bằng giá trị trả về.

## `scan`

```mermaid
sequenceDiagram
    participant C as commands::scan
    participant S as core::survey
    participant G as core::guard
    participant R as ReadPorts
    C->>S: survey(rules, policy, read, on_item)
    loop từng luật: locate
        S->>R: locator.locate
        R-->>S: các đường dẫn cache
        S->>R: paths.facts
        R-->>S: PathFacts
    end
    Note over S: hai luật chồng lên nhau thì giữ lại cả hai và không đo,<br/>trừ khi cùng chương trình, cùng thư mục và đúng một luật dọn một phần
    loop từng đường dẫn: approve
        S->>G: approve(facts, policy)
        G-->>S: ApprovedPath, hoặc Refusal thì item bị giữ lại
    end
    S->>R: meter.measure_together(mọi đường dẫn được duyệt)
    R-->>S: Measuring, đang đo ở các luồng khác
    loop từng luật: inspect
        loop từng đường dẫn được duyệt
            S->>R: measuring.finish, chờ nếu chưa đo xong
            R-->>S: Measurement
        end
        S->>R: prechecks.passes
        S->>R: apps.any_running, any_running_from
        S->>C: on_item(item)
    end
    S-->>C: Survey
    C->>C: render::survey
```

`on_item` được gọi sau mỗi luật để in kết quả dần, không phải chờ quét xong hết.

Các thư mục được đo cùng lúc, vì một thư mục để mọi file ở một chỗ chỉ giữ được một luồng bận. Kết quả được lấy theo đường dẫn, không theo thứ tự, nên không thể gán nhầm cho thư mục khác.

## `clean`

```mermaid
sequenceDiagram
    actor U as Người dùng
    participant C as commands::clean
    participant K as core
    participant G as core::guard
    participant R as ReadPorts
    participant W as WritePorts
    Note over C: Sai id, hoặc không có terminal mà thiếu --yes và --dry-run: mã 2, chưa quét gì.<br/>Khi có thư mục được chỉ định, --yes thiếu --only cũng vậy.
    C->>K: survey::survey, giống hệt scan, luôn đủ mọi luật
    K-->>C: Survey
    C->>U: render::about_named, luật được nêu tên mà bị giữ hoặc không có trên máy
    opt không có --only, --yes, --dry-run
        C->>U: prompt::choose
        U-->>C: các mục đã chọn
    end
    C->>K: plan::build(survey, chosen, removal)
    K-->>C: Plan, chưa chạm ổ đĩa
    C->>C: platform.tool_path, đường dẫn đầy đủ của từng công cụ
    C->>U: render::plan
    alt có --dry-run
        Note over U,W: Dừng ở đây. WritePorts chưa được tạo ra.
    else chạy thật
        opt không có --yes
            C->>U: prompt::confirm, mặc định là không
            U-->>C: đồng ý
        end
        C->>U: "Cleaning...", không in được thì dừng, chưa xoá gì
        C->>W: platform.open_writers, giờ mới có quyền ghi
        C->>R: space.available, trước khi xoá
        C->>K: clean::execute(plan, policy, read, write)
        loop từng bước: run_step
            K->>R: meter.measure lại, chỉ khi một repo hay bản checkout bên trong sẽ giữ mục này
            K->>R: prechecks.passes, apps.any_running, any_running_from, kiểm tra lại
            K->>R: locator.locate lại, chỉ với lệnh chính chủ
            K->>W: journal.started, không ghi được thì không xoá
            K->>R: paths.facts, đọc lại từ ổ đĩa
            K->>G: clear(approved, fresh, policy)
            alt được duyệt
                G-->>K: ClearedPath
                K->>W: perform: Trash, xoá thẳng hoặc lệnh chính chủ
            else bị từ chối
                G-->>K: Refusal, bỏ qua bước này
            end
            K->>W: journal.finished
        end
        K-->>C: danh sách Outcome
        C->>R: space.available, sau khi xoá
        C->>U: render::outcomes
    end
```

Ba điểm quan trọng:

- **Dry-run và chạy thật dùng chung một `Plan`** và cùng hàm in. Vì thế thứ được xem trước chính là thứ sẽ được làm.
- **Kiểm tra lại nằm sát lúc xoá.** Giữa `guard::clear` và `perform` không được chen thêm việc gì.
- **`clean::execute` là hàm duy nhất dẫn tới việc xoá,** cả cache lẫn thư mục build. Muốn rà soát an toàn thì bắt đầu đọc từ đây.

Trước mỗi câu hỏi, `terminal::discard_typed_input` bỏ mọi phím đã gõ trong lúc quét. Nếu không, Enter, `y`, Enter gõ sớm sẽ tự trả lời cả hai câu hỏi.

Hai câu hỏi đọc phím theo hai cách:

- **Chọn mục** đọc từng phím. Trong lúc đó `terminal::InterruptIgnored` bỏ qua `SIGINT`, nên Ctrl-C là huỷ (mã `0`) và con trỏ được hiện lại. Tín hiệu được trả về như cũ ngay sau câu hỏi, trước khi chạy bất kỳ công cụ nào.
- **Xác nhận** đọc trọn một dòng. Chỉ `y` hoặc `yes` rồi Enter mới là đồng ý, mọi thứ khác là không. Ctrl-C ở đây kết thúc chương trình như bình thường, chưa xoá gì.

## Tìm thư mục build: `scan <thư mục>`

Thư mục được gõ thẳng sau lệnh. `--projects <thư mục>` là cách viết cũ, vẫn chạy nhưng không hiện trong `--help`. `Folders::typed` gộp hai cách lại.

Một lỗi ở thư mục được chỉ định (không có, nằm ngoài home, được bảo vệ, là hoặc nằm trong thư mục build) dừng cả lệnh với mã `2`.

```mermaid
sequenceDiagram
    participant C as commands::projects
    participant S as core::projects
    participant E as evidence và checks
    participant G as core::guard
    participant R as ReadPorts
    C->>C: platform.policy_with_projects: check_project_root từng thư mục
    C->>S: survey(rules, policy, read)
    S->>R: projects.find, đi qua từng thư mục được chỉ định
    R-->>S: các thư mục mang tên và file ở cạnh của một luật
    loop từng thư mục: approve
        S->>G: approve_build_folder(facts, policy)
        opt luật có `[parts]`, và trong thư mục có thứ lạ
            S->>E: find_parts: thư mục con nào chắc chắn của công cụ
            E->>R: projects.entries
            S->>G: approve_build_folder từng phần
        end
    end
    S->>R: meter.measure_together(mọi thư mục được duyệt, hoặc chỉ các phần của nó)
    loop từng thư mục
        alt được duyệt
            S->>R: measuring.finish
            S->>E: judge: dấu, mục lạ, cách tạo lại
            E->>R: projects.entries
        else bị từ chối
            S->>E: rule_about: luật nào, để hiện
        end
    end
    loop từng thư mục chưa bị giữ
        S->>R: git.repository_of
    end
    S->>E: Above: lockfile của công cụ khác ở phía trên, tới gốc repo
    E->>R: projects.entries, một lần cho mỗi thư mục
    S->>R: git.sees_any_of_each, một câu hỏi cho mỗi repo, vài câu cùng lúc
    S->>R: git.sees_any_of_each, từng thư mục của repo chưa rõ
    S->>E: use_hold, gộp mọi thư mục
    E->>R: apps.any_running_from
    loop từng thư mục chưa bị giữ
        S->>E: project_hold
        E->>R: apps.any_working_in
    end
    S-->>C: ProjectSurvey
    C->>C: render::projects
```

Thư mục đã có lý do giữ lại thì không bị hỏi thêm. Thư mục bị chốt chặn từ chối thì không được đo. Thư mục qua được chốt chặn thì được đo để hiện dung lượng, kể cả khi bị giữ vì lý do khác. Khi chỉ một phần có thể đi, chỉ phần đó được đo, nên không thư mục nào bị đi qua hai lần. Git được hỏi một lần cho mọi thư mục trong cùng repo, và `any_running_from` một lần cho mọi thư mục. Câu trả lời gộp không sạch thì hỏi lại từng thư mục, để chỉ giữ đúng thư mục có lỗi. Riêng khi Git không trả lời kịp thì không hỏi lại: mọi thư mục trong câu hỏi đó đều bị giữ với lý do này, vì mỗi câu hỏi nữa có thể phải chờ lâu như vậy. `any_working_in` thì hỏi riêng cho từng thư mục.

## Xoá một thư mục build: `clean <thư mục>`

Phần trước câu hỏi giống `clean` ở trên, khác bốn điểm: khảo sát bằng `projects::survey`, không mục nào được chọn sẵn, `--only` không kèm `--yes` hay `--dry-run` vẫn để người dùng chọn (trong các thư mục của luật được nêu), và kế hoạch lập bằng `plan::build_for_projects` theo từng thư mục. Quyền ghi lấy bằng `platform.open_project_writers`. Trong `clean::execute`, mỗi thư mục đi qua các bước sau.

```mermaid
sequenceDiagram
    participant K as core::clean
    participant E as core::evidence
    participant G as core::guard
    participant R as ReadPorts
    participant W as WritePorts
    K->>R: meter.measure: repo hay bản checkout bên trong, phần không đọc được
    K->>R: apps: chạy từ trong thư mục, làm việc trong dự án
    K->>E: prove(rule, shown, folder)
    E->>R: projects.entries: file ở cạnh, dấu, mục lạ, lockfile
    E->>R: git.repository_of
    E->>R: projects.entries: các thư mục phía trên, tới gốc repo
    E->>R: git.sees_any
    E-->>K: Proof
    K->>R: apps: hỏi lại, vì Git có thể mất vài giây
    K->>W: journal.started, không ghi được thì không xoá
    K->>R: paths.facts, đọc lại từ ổ đĩa
    K->>G: clear_build_folder(approved, fresh, proof, policy)
    G-->>K: ClearedFolder
    K->>W: remover.trash_folder hoặc delete_folder
    W-->>K: chỗ của thư mục trong Thùng rác, nếu hệ thống có nói
    K->>W: journal.finished
```

**Khi chỉ một phần được xoá** (`Subject::Part`), mỗi phần là một bước và đi qua đúng các bước trên, với `prove_part` thay cho `prove`. Phần đó được đo, đọc lại và xoá. Git và các chương trình thì được hỏi về cả thư mục chứa nó. Bước "cả thư mục" không bao giờ tự thu lại thành từng phần: thứ lạ xuất hiện sau khi quét thì cả thư mục bị bỏ qua. Xem [thiết kế](2026-12-28-parts-of-target-design.md).

`shown` là cách tạo lại mà người dùng đã đọc trong kế hoạch. Nếu nay một lệnh khác mới tạo lại được thư mục, nó bị giữ với lý do `WayBackChanged`.

Sai ở bước nào thì thư mục đó bị bỏ qua hoặc báo lỗi, và các thư mục khác vẫn chạy. Cả thư mục vào Thùng rác thành một mục, và dòng `finished` của log ghi nó nằm ở đâu (`moved_to`). Không lệnh nào của công cụ được chạy.

## `explain`

```mermaid
flowchart LR
    main --> run["commands::explain::run"]
    run --> find["rule::find hoặc rule::find_project"]
    run --> render["render::rule hoặc render::project_rule"]
```

## Khi có lỗi

| Chuyện xảy ra | Xử lý |
|---|---|
| Một mục bị từ chối hoặc không đọc được | Là dữ liệu: `Item.hold`. Các mục khác vẫn chạy. |
| Hai mục trỏ vào cùng một thư mục, hoặc thư mục này nằm trong thư mục kia | Cả hai bị giữ lại với lý do `Overlaps`: không đếm dung lượng hai lần, và không xoá nhầm cache của ứng dụng đang chạy. Trừ hai lệnh của cùng một chương trình trên đúng một thư mục, khi đúng một lệnh chỉ dọn một phần |
| Đường dẫn bị thay bằng thứ khác sau khi quét | `Skipped(ChangedSinceScan)`, không xoá |
| Ứng dụng vừa được mở, hoặc một chương trình vừa chạy từ trong cache | `Skipped(AppRunning)` hoặc `Skipped(InUse)`, không xoá |
| Có một chương trình đang chạy mà không xem được | `UseUnknown` kèm lỗi, cho mọi mục đáng lẽ chọn được. Lúc xoá là `Skipped(UseUnknown)`, không xoá |
| Không ghi được log | `Failed`, không xoá |
| Một bước xoá lỗi | `Failed`, các bước sau vẫn chạy |
| Lỗi khiến cả lệnh không chạy được | `Err` đi thẳng lên `main` |

Chỉ `main` đổi lỗi thành mã thoát: `0` là xong, `1` là cả lệnh thất bại, `2` là sai tham số, `3` là có bước bị bỏ qua hoặc lỗi, hoặc một luật cache được nêu tên bằng `--only` đang bị giữ. Khi có thư mục được chỉ định, thư mục build bị giữ không làm mã thành `3`. Người dùng huỷ là `0`. Với `clean`, đầu ra bị đóng trước khi xoá là `1`, còn sau khi xoá thì giữ nguyên mã của kết quả.

## Quy tắc gọi hàm

**1. Một hàm hoặc điều phối, hoặc làm việc.** Hàm điều phối đọc như mục lục, không tự tính toán.

```rust
// Good: reads like a list of steps
fn hold_by_programs(inspected: &mut [Inspected], read: &ReadPorts<'_>) {
    hold_each(unheld(inspected).collect(), &|paths| use_hold(paths, read));
    for folder in unheld(inspected) {
        let project = project_of(&folder.rule, &folder.path, folder.repository.path());
        folder.hold = project_hold(&folder.rule.running, project, read);
    }
}
```

**2. Tách phần quyết định khỏi phần hành động.** `guard::approve` nhận `PathFacts` đã đọc sẵn chứ không tự đọc ổ đĩa. Nhờ vậy mọi trường hợp đều thử được mà không cần tạo file thật.

**3. Không gọi ngược và không gọi ngang giữa các use case.** `survey` không gọi `clean`, và ngược lại. `command` là nơi nối chúng lại.

**4. Truyền đúng thứ cần dùng.** Hàm chỉ cần luật thì nhận `&Rule`, không nhận cả `&Survey`. Hàm chỉ đọc thì không bao giờ nhận `WritePorts`.

**5. Không có trạng thái ngầm.** Không biến toàn cục thay đổi được, không singleton. Mọi thứ hàm cần đều nằm trong tham số.

**6. Tác dụng phụ phải lộ ra ở tên.** `measure`, `build`, `approve` không thay đổi gì. `execute`, `perform`, `trash_contents`, `delete_contents` thì có.

**7. Thoát sớm thay vì lồng nhau.** Trường hợp bị từ chối trả về trước, đường đi chính nằm sát lề trái.

## Khi thêm một chức năng

1. Viết tên các bước ra trước, thành một hàm điều phối.
2. Bước nào chạm vào hệ điều hành thì gọi qua cổng. Chưa có cổng thì khai báo trong `core::ports`.
3. Phần quyết định viết thành hàm thuần, có test riêng.
4. Cập nhật sơ đồ trong tài liệu này nếu thứ tự gọi thay đổi.
