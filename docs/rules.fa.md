<div dir="rtl">

# آموزش نوشتن قوانین بکاپ

[English](rules.md) | [برگشت به صفحهٔ اصلی](../README.fa.md)

برای بکاپ گرفتن لازم نیست چیزی بنویسی: روی پوشه راست‌کلیک کن و **بکاپ این پوشه** را بزن تا Pro File یک فایل قوانین با پیش‌فرض‌های خوب بسازد. این صفحه برای وقتی است که می‌خواهی قوانین را عوض کنی.

- [قوانین کجا هستند](#where)
- [کوتاه‌ترین فایلی که کار می‌کند](#shortest)
- [چه کسی اول تصمیم می‌گیرد](#order)
- [الگوها چطور کار می‌کنند](#patterns)
- [کنار گذاشتن فایل‌ها](#leave-out)
- [نگه داشتن فایل‌ها](#keep)
- [فایل‌ها چطور مقایسه می‌شوند](#compare)
- [نسخه‌های قدیمی و فایل‌های پاک‌شده](#old)
- [رمزگذاری](#encrypt)
- [لینک‌ها و دیسک‌ها](#links)
- [نمونه‌های آماده](#recipes)
- [اگر نتیجه آن چیزی نبود که می‌خواستی](#trouble)

<a id="where"></a>

## قوانین کجا هستند

هر بکاپ یک فایل متنی با قالب [TOML](https://toml.io) دارد. در برنامه: منوی گزینه‌ها، **بکاپ با قوانین خودت**، بعد زیر همان بکاپ **قوانین**. قوانین در پنج صفحه نشان داده می‌شوند: مسیرها، چه چیزهایی، مقایسه، نسخه‌های قدیمی، و صفحه‌ای برای امتحان قوانین روی یک فایل. هر تیک فقط یک خط فایل را عوض می‌کند و توضیح‌های خودت سر جایشان می‌مانند. با **دیدن متن قوانین** خود فایل را می‌بینی و هر چه در این صفحه آمده آنجا نوشتنی است.

**فهرست بکاپ** هم قانون کلی از همین نوع دارد. این قانون برای پوشه‌هایی از فهرست است که بکاپ جداگانه ندارند.

با **انتخاب فایل قوانین** می‌توانی فایلی را که خودت نوشته‌ای هم بدهی. فایل‌ها اینجا هستند و برنامهٔ ترمینال `pro-file-cli` هم همان‌ها را می‌خواند:

| سیستم | پوشه |
|---|---|
| لینوکس | <code dir="ltr">~/.config/pro-file/backups</code> |
| ویندوز | <code dir="ltr">%APPDATA%\pro-file\backups</code> |
| مک | <code dir="ltr">~/Library/Application Support/pro-file/backups</code> |

هیچ اشتباهی بی‌صدا رد نمی‌شود. اگر کلمه‌ای را غلط بنویسی، مثلاً `gitingore`، بکاپ شروع نمی‌شود و همان کلمه نشانت داده می‌شود.

<a id="shortest"></a>

## کوتاه‌ترین فایلی که کار می‌کند

</div>

```toml
name = "work"
source = "/home/me/work"

[destination]
path = "/media/me/BackUp/work"
```

<div dir="rtl">

هر چه ننویسی پیش‌فرض دارد. روی ویندوز مسیر را با `/` بنویس یا داخل گیومهٔ تکی بگذار: <code dir="ltr">"C:/Users/me/work"</code> یا <code dir="ltr">'C:\Users\me\work'</code>.

<a id="order"></a>

## چه کسی اول تصمیم می‌گیرد

برای هر فایل، اولین موردی که به آن بخورد برنده است:

1. **پوشه‌های ساخت** کامل کنار می‌روند (`rebuildable`). چیزی از داخلشان نگه داشته نمی‌شود، حتی با `always_keep`.
2. **`always_keep`** فایل را کپی می‌کند، هر چه پایین‌تر نوشته باشی.
3. **`not_needed`** کنارش می‌گذارد.
4. **فایل‌های خودت** (<code dir="ltr">.backupignore</code>) و بعد **<code dir="ltr">.gitignore</code>**.
5. گروه **`compare`** با <code dir="ltr">by = "skip"</code> کنارش می‌گذارد.
6. دربارهٔ **فایل ماشین مجازی** می‌پرسد (`vm_images`).
7. بقیه کپی می‌شوند.

وقتی کل یک دیسک بکاپ می‌شود، پوشه‌های خود سیستم‌عامل در بالاترین سطح آن، مثل <code dir="ltr">$RECYCLE.BIN</code>، <code dir="ltr">System Volume Information</code> و <code dir="ltr">lost+found</code>، همیشه کنار می‌روند.

<a id="patterns"></a>

## الگوها چطور کار می‌کنند

این‌ها برای فهرست‌های داخل فایل قوانین است: `always_keep`، `not_needed` و `match`.

| الگو | به چه می‌خورد |
|---|---|
| <code dir="ltr">*.db</code> | فایل‌هایی با این پسوند، در هر پوشه‌ای |
| <code dir="ltr">notes.txt</code> | فایل‌هایی دقیقاً با همین اسم، در هر پوشه‌ای |
| <code dir="ltr">/big.iso</code> | فقط همانی که مستقیم در پوشهٔ مبدأ است |
| <code dir="ltr">app/data/**</code> | همه چیز داخل `app/data`، تا هر عمقی |
| <code dir="ltr">app/*/cache.bin</code> | یک پوشه در میان؛ `*` هیچ‌وقت از `/` رد نمی‌شود |
| <code dir="ltr">**/raw/*.mov</code> | پوشهٔ `raw` در هر عمقی |
| <code dir="ltr">*.{pdf,bak}</code> | یکی از این دو پسوند |

- الگوی **بدون** `/` فقط به اسم فایل نگاه می‌کند. الگوی **با** `/` به کل مسیر، از پوشهٔ مبدأ به بعد.
- الگوها به **فایل** می‌خورند، نه پوشه. برای پوشه بنویس <code dir="ltr">folder/**</code>.
- حروف بزرگ و کوچک فرقی ندارند.
- علامت `[` معنی خاصی دارد. برای پوشه‌ای به اسم <code dir="ltr">[01]-notes</code> بنویس <code dir="ltr">[[]01]-notes/**</code>.

<code dir="ltr">.gitignore</code> و <code dir="ltr">.backupignore</code> همان [قالب معمول گیت](https://git-scm.com/docs/gitignore) را دارند. آنجا <code dir="ltr">folder/</code> به خود پوشه می‌خورد.

<a id="leave-out"></a>

## کنار گذاشتن فایل‌ها

**با فایل <code dir="ltr">.backupignore</code>** داخل هر پوشه‌ای که خواستی. مثل <code dir="ltr">.gitignore</code> است، ولی فقط برای بکاپ و کاری به گیت ندارد:

</div>

```gitignore
# .backupignore
*.tmp
logs/
```

<div dir="rtl">

**با `not_needed`** در فایل قوانین:

</div>

```toml
[ignore]
not_needed = ["*.iso", "videos/raw/**"]
```

<div dir="rtl">

**پوشه‌های ساخت** از روی چیزهای کنارشان شناخته می‌شوند، نه از روی اسم. پوشه‌ای که خودت اسمش را `target` گذاشته‌ای می‌ماند، مگر اینکه کنارش `Cargo.toml` باشد.

| نام در `rebuildable` | یعنی |
|---|---|
| `node` | `node_modules` کنار `package.json` |
| `next` | <code dir="ltr">.next</code> کنار `package.json` |
| `rust` | `target` کنار `Cargo.toml` |
| `python-venv` | پوشه‌ای که داخلش `pyvenv.cfg` هست |
| `pycache` | `__pycache__` |
| `cachedir` | پوشه‌ای که خود برنامه‌ها به عنوان کش علامت زده‌اند |

اگر می‌خواهی یکی از این‌ها کپی شود، از فهرست برش دار:

</div>

```toml
[ignore]
rebuildable = ["python-venv", "rust", "pycache", "cachedir"]   # node_modules کپی می‌شود
```

<div dir="rtl">

اگر نمی‌خواهی اصلاً به <code dir="ltr">.gitignore</code> نگاه کند: <code dir="ltr">gitignore = false</code>.

<a id="keep"></a>

## نگه داشتن فایل‌ها

در <code dir="ltr">.gitignore</code> معمولاً چیزهایی هست که در بکاپ لازمشان داری، مثل دیتابیس محلی یا <code dir="ltr">.env</code>. دو راه داری:

</div>

```toml
[ignore]
always_keep = [".env*", "*.sqlite", "app/data/**"]
```

<div dir="rtl">

یا در <code dir="ltr">.backupignore</code> که زورش از <code dir="ltr">.gitignore</code> بیشتر است:

</div>

```gitignore
!app/dist/
```

<div dir="rtl">

اگر هیچ‌کدام را ننویسی هم بی‌صدا گم نمی‌شوند: قبل از کپی می‌پرسد **این‌ها هم بکاپ شوند؟** و جوابت را در قوانین می‌نویسد.

> **توجه:** اگر `always_keep` را خودت بنویسی، جای فهرست پیش‌فرض را می‌گیرد. اگر <code dir="ltr">".env*"</code> و <code dir="ltr">"*.sqlite"</code> را می‌خواهی، در آن نگهشان دار.

<a id="compare"></a>

## فایل‌ها چطور مقایسه می‌شوند

فقط فایل‌های عوض‌شده کپی می‌شوند. `by` می‌گوید تغییر چطور پیدا شود. **اولین گروهی** که به فایل بخورد حساب است و بقیهٔ فایل‌ها با `size+mtime` مقایسه می‌شوند.

| `by` | چه چیزی را می‌خواند | مناسب برای |
|---|---|---|
| `hash` | کل فایل | کد و سند |
| `sample` | اول، وسط و آخر | فایل‌های بزرگی که عوض می‌شوند |
| `size+mtime` | هیچ، فقط اندازه و تاریخ | بقیهٔ فایل‌ها |
| `size` | هیچ، فقط اندازه | فیلم و موسیقی |
| `skip` | | فایل را کنار می‌گذارد |

</div>

```toml
[[compare]]
match = ["*.rs", "*.md"]
by    = "hash"

[[compare]]
match = ["*.mp4", "*.mkv"]
by    = "size"
```

<div dir="rtl">

`sample` و `size` ممکن است تغییری را نبینند. **مقایسهٔ کامل محتوا** در برنامه، یا <code dir="ltr">--full</code> در ترمینال، یک بار همه چیز را کامل می‌خواند.

> **توجه:** تا وقتی هیچ گروهی ننویسی، کد و متن با `hash` و فیلم و موسیقی با `size` مقایسه می‌شوند. اولین `[[compare]]` که بنویسی جای همهٔ این پیش‌فرض‌ها را می‌گیرد.

<a id="old"></a>

## نسخه‌های قدیمی و فایل‌های پاک‌شده

</div>

```toml
[safety]
replaced      = "versions"   # یا "overwrite"
gone_from_src = "archive"    # یا "leave" و "delete"
keep_days     = 30           # صفر یعنی برای همیشه
stall_seconds = 20           # اگر این مدت چیزی جلو نرود، از آن فایل می‌گذرد
```

<div dir="rtl">

- `replaced` برای فایلی است که عوض شده: `versions` نسخهٔ قبلی را نگه می‌دارد و `overwrite` نه.
- `gone_from_src` برای فایلی است که پاک کرده‌ای: `archive` نسخه‌اش را به اندازهٔ `keep_days` کنار می‌گذارد، `leave` همان‌جا نگهش می‌دارد و `delete` همان موقع پاکش می‌کند.

هر دو در پوشهٔ <code dir="ltr">.backup-state</code> خود بکاپ هستند، زیر `versions` و `archive`، با تاریخ و همان مسیر قبلی. اگر یکباره بیشتر از نصف فایل‌ها ناپدید شده باشند، بکاپ تا وقتی تأیید نکنی اجرا نمی‌شود، چون معمولاً یعنی دیسکی وصل نیست.

<a id="encrypt"></a>

## رمزگذاری

این بخش را با دست ننویس. زیر بکاپ **رمزگذاری** را بزن، یا <code dir="ltr">pro-file-cli encrypt rules.toml</code> را اجرا کن. رمز را می‌پرسد و این را اضافه می‌کند:

</div>

```toml
[encrypt]
match = [".env*", "*.pem", "*.key", "id_rsa", "id_ed25519"]
key   = "..."
```

<div dir="rtl">

بعد از آن می‌توانی `match` را عوض کنی، ولی به `key` دست نزن. بکاپ گرفتن رمز نمی‌خواهد، فقط برگرداندن می‌خواهد. **اگر رمز را گم کنی، آن فایل‌ها با هیچ راهی باز نمی‌شوند.** اسم، اندازه و تاریخ فایل‌ها پنهان نمی‌شود.

<a id="links"></a>

## لینک‌ها و دیسک‌ها

</div>

```toml
[links]
supported   = "keep"     # یا "record" و "skip"
unsupported = "record"   # یا "skip"
```

<div dir="rtl">

برنامه هیچ لینکی را دنبال نمی‌کند، پس لینک‌هایی که دور خودشان می‌چرخند مشکلی نمی‌سازند. `record` فقط لینک را یادداشت می‌کند و موقع برگرداندن دوباره می‌سازدش. `unsupported` برای مقصدهایی است که لینک را نگه نمی‌دارند، مثل دیسک exFAT.

روی لینوکس می‌توانی دیسک را با شناسه‌اش بنویسی تا هر جا مانت شد پیدا شود. شناسه‌ها را <code dir="ltr">lsblk -o NAME,LABEL,UUID</code> نشان می‌دهد. در این حالت `path` مسیری داخل همان دیسک است:

</div>

```toml
[destination]
disk = "uuid:1234-ABCD"
path = "backup/work"
```

<div dir="rtl">

<a id="recipes"></a>

## نمونه‌های آماده

**پروژه‌ها، همراه دیتابیس‌های محلی و فایل‌های حساس**

</div>

```toml
name = "projects"
source = "/home/me/projects"

[destination]
path = "/media/me/BackUp/projects"

[ignore]
always_keep = [".env*", "*.sqlite", "*.db"]
not_needed  = ["*.log", "*.iso"]
```

<div dir="rtl">

**عکس و فیلم: چیزی دور ریخته نشود و مقایسه سریع باشد**

</div>

```toml
name = "media"
source = "/home/me/Pictures"

[destination]
path = "/media/me/BackUp/pictures"

[ignore]
gitignore   = false
rebuildable = []

[[compare]]
match = ["*.jpg", "*.raw", "*.mp4", "*.mov"]
by    = "size+mtime"

[safety]
gone_from_src = "leave"   # چیزی که اینجا پاک کنی در بکاپ می‌ماند
```

<div dir="rtl">

**کپی عین مبدأ، بدون تاریخچه**

</div>

```toml
name = "mirror"
source = "/home/me/work"

[destination]
path = "/media/me/BackUp/work"

[ignore]
gitignore   = false
rebuildable = []
vm_images   = "copy"

[safety]
replaced      = "overwrite"
gone_from_src = "delete"
```

<div dir="rtl">

> **هشدار:** با نمونهٔ آخر، فایلی که اشتباهی پاک شود بعد از بکاپ بعدی از بکاپ هم پاک می‌شود.

<a id="trouble"></a>

## اگر نتیجه آن چیزی نبود که می‌خواستی

بپرس کدام قانون تصمیم گرفته:

</div>

```console
$ pro-file-cli explain rules.toml app/other.db
left out: "*.db" in .gitignore

$ pro-file-cli explain rules.toml shop/node_modules/x/i.js
left out: can be rebuilt (Node)
```

<div dir="rtl">

در برنامه همین کار **قوانین** و بعد **امتحان قوانین روی یک فایل** است. قبل از کپی هم فهرست همهٔ چیزهایی که کنار می‌مانند، با دلیلشان، نشان داده می‌شود.

| چیزی که می‌بینی | دلیل احتمالی |
|---|---|
| <code dir="ltr">not_needed = ["folder"]</code> اثری ندارد | الگوها به فایل می‌خورند. بنویس <code dir="ltr">folder/**</code> |
| `always_keep` داخل `node_modules` اثری ندارد | پوشه‌های ساخت اول بررسی می‌شوند. `node` را از `rebuildable` بردار |
| <code dir="ltr">!file</code> در <code dir="ltr">.backupignore</code> اثری ندارد | پوشه‌اش کنار گذاشته شده. اول پوشه را برگردان: <code dir="ltr">!folder/</code> |
| قانونی که `[name]` دارد اثری ندارد | کروشهٔ باز را <code dir="ltr">[[]</code> بنویس |
| می‌گوید مقصد هنوز آماده نشده | دیسک درست وصل است؟ اگر بله، یک بار **آماده کردن مقصد** را بزن یا `init` را اجرا کن |

</div>
