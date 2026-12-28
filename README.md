# Pro File

فایل‌منیجری با ظاهر مک برای لینوکس، ویندوز و مک. تا الان این‌ها ساخته شده‌اند:

- **پنجرهٔ برنامه** (`pro-file`): مرور فایل‌ها، کپی، انتقال، سطل زباله، پیش‌نمایش و جستجو
- **سلامت دیسک**: وضعیت سخت‌افزار، اسکن سطح، نجات فایل‌ها و تعمیر (فعلاً فقط لینوکس)
- **موتور بکاپ** با خط فرمان (`pro-file-cli`). هنوز به پنجره وصل نیست.

## پنجره

```sh
cargo build --release -p pro-file-app    # target/release/pro-file
pro-file /path/to/folder             # بدون مسیر، پوشهٔ خانه باز می‌شود
```

| کلید | کار |
|---|---|
| `Enter`، `Backspace` | باز کردن، پوشهٔ بالاتر |
| `Space`، `Ctrl+I` | پیش‌نمایش سریع، اطلاعات |
| `F2`، `Delete`، `Shift+Delete` | تغییر نام، سطل زباله، حذف همیشگی |
| `Ctrl+C`، `Ctrl+X`، `Ctrl+V`، `Ctrl+D` | کپی، برش، چسباندن، نسخهٔ دوم |
| `Ctrl+Z` | برگرداندن آخرین کار |
| `Ctrl+1`، `Ctrl+2`، `Ctrl+3` | آیکون، فهرست، ستونی |
| `Ctrl+T`، `Ctrl+W`، `Ctrl+Tab` | تب تازه، بستن تب، تب بعدی |
| `Ctrl+F`، `Ctrl+L`، `Ctrl+H` | جستجو، نوشتن مسیر، فایل‌های پنهان |

کشیدن فایل روی همان دیسک منتقلش می‌کند و روی دیسک دیگر کپی. `Ctrl` همیشه کپی و `Shift` همیشه انتقال است.

محدودیت‌های فعلی:

- کپی و چسباندن بین Pro File و فایل‌منیجرهای دیگر کار نمی‌کند.
- فیلم داخل پیش‌نمایش پخش نمی‌شود و با برنامهٔ خودش باز می‌شود.
- روی مک، برگرداندن از سطل زباله باید از خود سیستم انجام شود.

## بکاپ

```sh
cargo build --release                # target/release/pro-file-cli

pro-file-cli sample > rules.toml             # نمونهٔ فایل قوانین؛ source و destination را عوض کن
pro-file-cli init rules.toml                 # یک بار، برای آماده کردن پوشهٔ مقصد
pro-file-cli plan rules.toml                 # فقط نشان می‌دهد چه می‌شود
pro-file-cli sync rules.toml                 # نقشه را نشان می‌دهد، می‌پرسد، بعد اجرا می‌کند
pro-file-cli explain rules.toml app/.env     # کدام قانون دربارهٔ این فایل تصمیم می‌گیرد
pro-file-cli verify  /path/to/backup         # کل بکاپ را با هش‌ها مقایسه می‌کند
pro-file-cli restore /path/to/backup new-dir # پروژه را در پوشه‌ای خالی برمی‌گرداند
```

کد خروج: `0` کامل، `1` متوقف شد، `2` تمام شد ولی چند فایل نیاز به بررسی دارد.

## آزمون‌ها

```sh
cargo test
PRO_FILE_TEST_DIR=/media/disk/tmp cargo test   # همان آزمون‌ها روی یک دیسک دیگر

# پنجره، با موس و صفحه‌کلید واقعی در Chrome بدون پنجره (به node 22 و ImageMagick نیاز دارد)
cargo build -p pro-file-files --example bridge
node app/tests/ui.mjs target/debug/examples/bridge /an/empty/folder

# سلامت و تعمیر، روی دیسک‌های مجازی. به میزکار لینوکس با UDisks نیاز دارد
cargo test -p pro-file-disk -- --ignored --test-threads=1
```

## ساخت نصب‌کننده‌ها

گیت‌هاب با هر تغییر خودش می‌سازدشان. در تب Actions، آخرین اجرای **Build** را باز کن؛ فایل‌ها پایین همان صفحه‌اند:

| سیستم | فایل |
|---|---|
| لینوکس | `.deb`، `.rpm`، `.AppImage` |
| ویندوز | `.msi`، `-setup.exe` |
| مک | `.dmg` برای اینتل و اپل |

اگر برچسبی مثل `v0.1.0` بفرستی، یک Release پیش‌نویس هم با همین فایل‌ها ساخته می‌شود.

برنامه امضای رسمی ندارد، پس ویندوز و مک بار اول هشدار می‌دهند. روی مک: System Settings، بخش Privacy & Security، دکمهٔ Open Anyway.
