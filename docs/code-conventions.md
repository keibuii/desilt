# Quy ước code

Điều gì máy kiểm tra được thì để máy kiểm tra. Phần còn lại là để người đọc hiểu nhanh.

## Chạy trước khi đẩy code

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

Test nào tạo ổ ảo hoặc tạo rồi ký một chương trình mới thì gắn `#[ignore = "<nó làm gì với máy>; CI runs it"]`. Lý do: chạy dồn dập các test này từng làm `newfs_apfs` treo lại sau khi test xong, và có thể đã làm dịch vụ kiểm tra chữ ký của macOS (`syspolicyd`) sập. CI chạy tất cả bằng `cargo test --workspace -- --include-ignored`.

CI chạy cả bốn lệnh này, riêng lệnh test có thêm phần vừa nói. Không qua thì không merge.

## Ngôn ngữ

| Ở đâu | Dùng |
|---|---|
| Tên trong code, comment, commit, PR, chữ in ra màn hình, luật | Tiếng Anh |
| Tài liệu trong `docs/` | Tiếng Việt |
| README | Tiếng Anh, kèm bản tiếng Việt |

## Máy kiểm tra

`Cargo.toml` ở gốc, mỗi crate bật bằng `[lints] workspace = true`:

```toml
[workspace.lints.rust]
unused_must_use = "deny"
unsafe_op_in_unsafe_fn = "deny"

[workspace.lints.clippy]
unwrap_used = "deny"
expect_used = "deny"
undocumented_unsafe_blocks = "deny"
disallowed_methods = "deny"
too_many_arguments = "deny"
too_many_lines = "deny"
excessive_nesting = "deny"
```

`clippy.toml`:

```toml
too-many-arguments-threshold = 4
too-many-lines-threshold = 40
excessive-nesting-threshold = 4
allow-unwrap-in-tests = true
allow-expect-in-tests = true
disallowed-methods = [
  { path = "std::fs::remove_file", reason = "only platform::remover may delete" },
  { path = "std::fs::remove_dir", reason = "only platform::remover may delete" },
  { path = "std::fs::remove_dir_all", reason = "only platform::remover may delete" },
  { path = "std::fs::rename", reason = "only platform::remover may move files" },
  { path = "std::process::Command::new", reason = "only platform::tools may start programs" },
]
```

Thêm ở đầu `lib.rs`: `core` có `#![forbid(unsafe_code)]`, còn `core` và `platform` đều có `#![deny(clippy::print_stdout, clippy::print_stderr)]`.

Muốn tắt một luật lint thì dùng `#[expect(..., reason = "...")]` ngay tại hàm đó. Không dùng `#[allow]`, và không tắt cho cả file.

## Độ dài và kích thước

Rust không có class. Vai trò đó do `struct` cùng các khối `impl` của nó đảm nhận, nên giới hạn được đặt cho chúng.

| Thứ | Nên | Tối đa | Ai kiểm tra |
|---|---|---|---|
| Hàm, số dòng code | 20 | 40 | clippy |
| Hàm, số tham số | 3 | 4 | clippy |
| Hàm, số cấp lồng nhau | 1 | 2 | clippy, xem ghi chú |
| `struct`, số trường | 5 | 8 | người review |
| `struct` cùng mọi `impl` của nó, số dòng code | 100 | 200 | người review |
| `struct`, số hàm `pub` | 5 | 10 | người review |
| `trait`, số hàm | 1 đến 2 | 5 | người review |
| `enum`, số trường trong một nhánh | 1 | 3 | người review |
| File, số dòng code không tính test | 200 | 400 | script trong CI |

Cách đếm:

- "Dòng code" không tính dòng trống và comment. Vì thế không cần bớt comment để hàm ngắn lại.
- `enum` không giới hạn số nhánh, vì `match` đã buộc xử lý đủ.
- Hàm test theo cùng giới hạn hàm. File chỉ chứa test không bị giới hạn.
- Clippy tính cả khối `impl` là một cấp lồng. Nó chặn từ cấp thứ ba trong `impl`, nhưng hàm nằm ngoài `impl` thì tới cấp thứ tư mới chặn. Quy ước vẫn là hai cho cả hai trường hợp.
- Clippy không có luật cho kích thước kiểu và file. Số dòng của file do `scripts/check-size.sh` kiểm tra. Script chỉ bỏ qua module test viết ngay trong file (từ `#[cfg(test)]` rồi `mod <tên> {` tới dấu `}` ở đầu dòng); `#[cfg(test)]` đặt trên thứ khác vẫn được đếm tiếp.

**Vượt mức "nên"** thì tự hỏi có tách được không. **Vượt mức "tối đa"** thì phải tách:

| Dấu hiệu | Cách tách |
|---|---|
| Hàm có các đoạn ngăn nhau bằng dòng trống hoặc comment | Mỗi đoạn thành một hàm có tên |
| Hàm có vòng lặp chứa nhiều việc | Phần thân vòng lặp thành một hàm |
| `struct` có nhóm trường chỉ vài hàm dùng | Tách nhóm đó thành kiểu riêng |
| `trait` mà bản giả trong test phải viết hàm không dùng tới | Tách thành các trait nhỏ hơn |
| File có hai nhóm hàm không gọi nhau | Tách thành hai module |

Đừng tách chỉ để đủ số. Nếu đoạn tách ra không đặt được một cái tên rõ nghĩa thì giữ nguyên, và ghi lý do bằng `#[expect(clippy::too_many_lines, reason = "...")]`. Trường hợp hợp lệ thường gặp nhất là một `match` dài mà mỗi nhánh chỉ có một dòng.

## Đặt tên

- **Hàm là động từ, kiểu là danh từ:** `measure`, `clear_target`; `Plan`, `ApprovedPath`.
- **Tên nói kết quả, không nói cách làm:** `reclaimable`, không phải `sum_private_sizes`.
- **Hàm trả về `bool` đọc như câu hỏi:** `is_running`, `is_selectable`.
- **Không viết tắt,** trừ từ ai cũng hiểu như `id`, `os`.
- **Không dùng tên rỗng nghĩa:** `utils`, `helper`, `manager`, `data`, `handle`.
- **Một khái niệm một tên.** Dùng đúng các từ sau trong toàn bộ mã:

| Từ | Nghĩa |
|---|---|
| rule | một luật trong `rules/` |
| target | một đường dẫn cụ thể mà luật tìm ra |
| item | một luật cache cùng các target và trạng thái của nó |
| build folder | một thư mục build tìm thấy trong dự án, cùng luật và trạng thái của nó |
| survey | kết quả của một lần quét |
| plan, step | những việc sẽ làm, một việc |
| outcome | kết quả của một step |
| hold | lý do một item hay build folder chưa được phép xoá |

## Hàm

- Một hàm làm một việc. Nếu phải mô tả nó bằng chữ "và" thì tách ra.
- Cần hơn 4 tham số thì gom chúng thành một kiểu có tên. Giới hạn độ dài xem ở mục trên.
- Không dùng tham số `bool` để đổi hành vi. Dùng enum: `Removal::Trash`, `Removal::Permanent`.
- Thoát sớm khi gặp trường hợp bị từ chối, thay vì lồng thêm một cấp.
- Thứ tự gọi và cách chia tầng xem [call-flow.md](call-flow.md).

## Kiểu dữ liệu

- Không để số và chuỗi trần mang nghĩa riêng: dùng `Bytes(u64)`, `RuleId(String)`.
- Trạng thái sai thì không biểu diễn được. Ví dụ `ApprovedPath` chỉ tồn tại sau khi qua chốt chặn.
- Trường để private nếu bên ngoài sửa vào sẽ phá vỡ ý nghĩa của kiểu.
- `match` trên enum của dự án phải liệt kê đủ nhánh, không dùng `_`. Khi thêm nhánh mới, trình biên dịch sẽ chỉ ra mọi chỗ cần sửa.

## Lỗi

- Không `unwrap`, `expect` hay `panic!` ngoài test.
- Lỗi của một mục là **dữ liệu** (`Hold`, `Status`). Chỉ dùng `Err` khi việc đang làm không thể tiếp tục.
- Không nuốt lỗi. `let _ =` trước một `Result` phải kèm comment nói vì sao bỏ qua được.
- Thông báo cho người dùng nói chuyện gì xảy ra và làm gì tiếp. Chỉ viết trong `cli/render.rs`.
- **Không chắc thì không xoá.** Đọc không được, so không khớp, hay giá trị lạ đều dẫn tới bỏ qua mục đó.

## `unsafe`

Chỉ có trong `platform`. Mỗi khối ngắn nhất có thể, nằm trong một hàm an toàn, và có comment `// SAFETY:` nói vì sao đúng. Dữ liệu hệ điều hành trả về phải được kiểm tra độ dài trước khi đọc.

## Comment

- Comment nói **vì sao**, còn code nói làm gì. Comment chỉ nhắc lại code thì xoá đi.
- Kiểu và hàm `pub` có một câu mô tả bằng `///`.
- Hành vi lạ của hệ điều hành phải ghi kèm nguồn, hoặc tên bài test chứng minh.
- Không để code bị comment lại. Không để `TODO` mà không có số issue.

## Tài liệu và biểu đồ

- Biểu đồ trong file `.md` viết bằng **Mermaid**, không vẽ bằng ký tự và không dán ảnh. GitHub hiển thị được trực tiếp, và thay đổi xem được trong diff.
- `sequenceDiagram` cho thứ tự gọi hàm, `flowchart` cho cấu trúc và các bước.
- Một biểu đồ nói một ý. `flowchart` trên khoảng 15 nút, hoặc `sequenceDiagram` trên 6 cột, thì tách ra.
- Cây thư mục và ví dụ màn hình terminal vẫn để dạng chữ, vì đó không phải biểu đồ.

## Test

- Viết test trước cho phần quyết định: chốt chặn, tính dung lượng, lập kế hoạch.
- Tên test là một câu khẳng định: `skips_a_path_replaced_after_the_scan`.
- `core` được thử bằng cổng giả, không chạm ổ đĩa.
- `platform` được thử trong thư mục tạm hoặc ổ APFS ảo. **Không bao giờ dùng home thật.** Test chỉ xoá file do chính nó vừa tạo.
- Sửa lỗi thì phải có một test thất bại trước khi sửa.
- Script thử xoá thật nằm trong `scripts/verify/` và chỉ chạy được trên máy dùng một lần của GitHub: `scripts/check-verify.sh` trong CI kiểm tra rằng script nào cũng nạp `lib.sh`, nơi có chốt chặn đó, trước mọi lệnh khác.
- Mỗi luật, kể cả luật trong `rules/projects`, có `fixture.toml` với ít nhất một đường dẫn trong `must_go` và một trong `must_stay`:

```toml
must_go = ["Library/Caches/Microsoft Edge/Default/Cache/data_0"]
must_stay = ["Library/Application Support/Microsoft Edge/Default/Bookmarks"]
```

## Thư viện ngoài

**Mọi thư viện phải là mã nguồn mở.** Quy định này áp dụng cho cả thư viện gián tiếp, thư viện chỉ dùng khi test, và công cụ build.

| Giấy phép | Dùng được không |
|---|---|
| MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 | Có |
| MPL-2.0 | Có. Nếu sửa file của thư viện thì phải công bố phần sửa đó. |
| GPL, LGPL, AGPL | Không. Là mã nguồn mở, nhưng ràng buộc của chúng không hợp với việc phát hành binary theo một giấy phép thoáng. |
| BUSL, SSPL, Elastic License, Commons Clause | Không. Xem được mã nguồn nhưng không phải mã nguồn mở. |
| Không ghi giấy phép | Không. Không ghi nghĩa là không được phép dùng. |

API có sẵn của macOS và Windows không tính là thư viện, vì chúng thuộc về hệ điều hành và không được đóng gói kèm.

CI kiểm tra bằng [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), theo `deny.toml` ở gốc repo:

```toml
[licenses]
allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0"]
confidence-threshold = 0.9
private = { ignore = true }

[sources]
unknown-registry = "deny"
unknown-git = "deny"

[advisories]
yanked = "deny"
```

Thư viện chỉ lấy từ crates.io, không lấy thẳng từ link git. Giấy phép chưa có trong danh sách thì thêm bằng một PR riêng, sau khi xác nhận nó được [OSI công nhận](https://opensource.org/licenses) và hợp với MIT.

Mã nguồn mở là điều kiện cần, chưa phải đủ. Mỗi thư viện làm binary to hơn và thêm code lạ vào một tool có quyền xoá file. Chỉ thêm khi tự viết thì tốn công hoặc dễ sai hơn, và PR phải nói rõ:

- dùng để làm gì, vì sao không tự viết
- giấy phép gì
- làm binary tăng bao nhiêu

`Cargo.lock` luôn được commit.
