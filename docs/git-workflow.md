# Quy trình Git

Mục tiêu: `main` lúc nào cũng phát hành được, và đọc lịch sử là hiểu vì sao code thay đổi.

## Nhánh

- `main` là nhánh dài hạn duy nhất. Không đẩy lên `main` thứ chưa qua PR và CI, trừ commit đầu tiên tạo repo.
- Mỗi việc một nhánh, tách từ `main` mới nhất, nên sống vài ngày trở lại.
- Tên nhánh là `<loại>/<mô-tả-ngắn>`, tiếng Anh, chữ thường:

```
feat/scan-command
fix/symlinked-cache-root
rule/edge-cache
docs/architecture
```

## Commit

Theo [Conventional Commits](https://www.conventionalcommits.org/):

```
<loại>(<phạm vi>): <việc đã làm, thể mệnh lệnh, tiếng Anh>

<vì sao cần thay đổi, và điều gì người đọc sau cần biết>

<trailer>
```

| Loại | Dùng khi |
|---|---|
| `feat` | thêm khả năng mới cho người dùng |
| `fix` | sửa lỗi |
| `rule` | thêm hoặc đổi luật dọn dẹp |
| `perf` | nhanh hơn hoặc nhẹ hơn, có số đo trước và sau |
| `refactor` | đổi cấu trúc, không đổi hành vi |
| `test` | chỉ thêm hoặc sửa test |
| `docs` | chỉ sửa tài liệu |
| `build`, `ci`, `chore` | công cụ, CI, việc lặt vặt |

Phạm vi là `core`, `platform`, `cli`, hoặc id của luật. Bỏ trống nếu thay đổi trải rộng.

**Quy tắc:**

- Dòng đầu tối đa 72 ký tự, không có dấu chấm cuối.
- Mỗi commit một ý, và tự nó build được, qua được test.
- Không trộn đổi cấu trúc với đổi hành vi. Tách thành hai commit.
- Phần thân nói **vì sao**. Bỏ được nếu dòng đầu đã đủ rõ.
- Thay đổi phá tương thích: thêm `!` sau loại, và một dòng `BREAKING CHANGE:` ở cuối.
- Nếu có AI cùng viết thì ghi `Co-Authored-By`. **Không** đưa link phiên làm việc AI vào commit hay PR.

**Ví dụ tốt:**

```
fix(core): refuse a cache root that contains a protected folder

A rule pointing at ~/Library passed the guard because only the
folder itself was compared, not what it contains.
```

```
rule(edge-cache): add Microsoft Edge cache

Source: Chromium, docs/user_data_dir.md. Edge is built on Chromium.
It has not been tried yet, so it is shown and cannot be cleaned.
```

**Không dùng:** `update code`, `fix bug`, `wip`, `final`.

## Không bao giờ commit

- Khoá, mật khẩu, token.
- Đường dẫn thật có tên người dùng, log hay kết quả quét từ máy thật. Thay bằng `~`.
- Code chép từ Mole (GPL-3.0) hay luật chép từ winapp2 (CC-BY-SA-4.0).

## Pull request

- Mỗi PR một mục đích. Nên dưới khoảng 400 dòng thay đổi, không tính file sinh tự động.
- **Mỗi luật mới một PR.** Ghi kết quả thử (`verified`) của nhiều luật thì chung một PR được, mỗi luật một commit.
- Tiêu đề PR viết đúng dạng commit. Khi gộp các commit của nhánh thành một, đó là dòng đầu của commit.
- Nội dung gồm: vấn đề, cách giải quyết, đã kiểm tra bằng cách nào.

**Vùng nhạy cảm:** `core/guard.rs`, `core/checks.rs`, `core/plan.rs`, `core/clean.rs`, `platform/remover.rs`, `platform/tools.rs` và `rules/`. PR chạm vào đây phải có thêm:

- [ ] Test cho trường hợp **bị từ chối**, không chỉ trường hợp thành công
- [ ] Đã chạy `clean --dry-run` trên máy thật và đọc kết quả. Không đăng kết quả lên, vì repo công khai
- [ ] Với luật: link nguồn chính thức, và `verified` là `pending` hoặc lấy từ một lần thử trên máy dùng một lần
- [ ] Câu trả lời cho câu hỏi: nếu đoạn này sai thì người dùng mất gì?

## Merge

Lịch sử của `main` là một đường thẳng, và mỗi commit hoàn tác được bằng một lần `git revert`:

- Bình thường mỗi PR thành **một commit** trên `main`: gộp các commit của nhánh lại trước khi merge.
- PR mà từng commit tự đứng được, như mở khoá nhiều luật, thì **giữ nguyên các commit**. Muốn khoá lại một luật thì chỉ hoàn tác commit của luật đó.

Merge bằng cách đẩy đúng commit đã qua CI, không bấm nút trên GitHub, vì nút đó tạo commit mới và có thể ghi email riêng của tài khoản vào đó:

```bash
git push origin <commit>:refs/heads/main
```

Khi bật bảo vệ nhánh `main` thì chỉ đòi CI xanh, không đòi merge qua PR, nếu không GitHub sẽ từ chối lệnh trên.

Điều kiện:

1. CI xanh.
2. Nhánh đã rebase lên `main` mới nhất.
3. Mọi góp ý đã được xử lý.
4. Có một người khác duyệt. Khi dự án mới có một người thì tự merge được, nhưng PR ở vùng nhạy cảm phải được đọc lại toàn bộ diff trên GitHub trước khi đẩy.

Cập nhật nhánh bằng rebase, không merge `main` vào nhánh:

```bash
git fetch origin
git rebase origin/main
git push --force-with-lease
```

`--force-with-lease` chỉ dùng trên nhánh của mình. Không bao giờ force push lên `main`. Merge xong thì xoá nhánh.

## Khi `main` hỏng

Hoàn tác trước, tìm nguyên nhân sau: `git revert <commit>` qua một PR. Lỗi có thể làm mất dữ liệu người dùng được ưu tiên trên mọi việc khác, và phải kèm test tái hiện.

## Phát hành

- Theo [SemVer](https://semver.org/), tag dạng `v0.1.0`.
- **Luật mới hoặc luật xoá nhiều hơn trước là bản minor, không bao giờ là patch.** Người dùng phải thấy điều đó trong ghi chú phát hành.
- Bản patch chỉ sửa lỗi, hoặc làm tool xoá ít hơn.
- Ghi chú phát hành có mục riêng "What is now removed", liệt kê luật mới và luật đã đổi.
