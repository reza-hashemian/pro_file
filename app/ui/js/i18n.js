const TEXT = {
  fa: {
    places: 'موارد دلخواه', disks: 'دیسک‌ها', home: 'خانه', desktop: 'میز کار', documents: 'سندها', downloads: 'دانلودها',
    pictures: 'عکس‌ها', music: 'موسیقی', videos: 'فیلم‌ها', trash: 'سطل زباله', root: 'دیسک سیستم',
    back: 'عقب', forward: 'جلو', up: 'پوشهٔ بالاتر', tiles: 'آیکون', list: 'فهرست', cols: 'ستونی', search: 'جستجو', options: 'گزینه‌ها',
    name: 'نام', time: 'تغییر', size: 'اندازه', kind: 'نوع', newTab: 'تب تازه', closeTab: 'بستن تب',
    close: 'بستن', minimize: 'کوچک کردن', maximize: 'بزرگ کردن', eject: 'جدا کردن دیسک',
    open: 'باز کردن', openTab: 'باز کردن در تب تازه', look: 'پیش‌نمایش سریع', info: 'اطلاعات', rename: 'تغییر نام', cut: 'برش', copy: 'کپی',
    paste: 'چسباندن', duplicate: 'ساختن نسخهٔ دوم', copyPath: 'کپی مسیر', toTrash: 'انداختن در سطل زباله', deleteNow: 'حذف برای همیشه',
    newFolder: 'پوشهٔ تازه', newFolderName: 'پوشهٔ تازه', terminal: 'باز کردن ترمینال', selectAll: 'انتخاب همه', refresh: 'تازه کردن',
    undo: 'برگرداندن', restore: 'برگرداندن به جای قبلی', emptyTrash: 'خالی کردن سطل زباله', cancel: 'انصراف', ok: 'باشه',
    showHidden: 'نمایش فایل‌های پنهان', theme: 'ظاهر', auto: 'مثل سیستم', light: 'روشن', dark: 'تیره', language: 'English',
    items: '{n} مورد', selected: '{n} مورد از {all}', free: '{size} خالی', found: '{n} نتیجه', searching: 'در حال جستجو، {n} نتیجه تا اینجا',
    limited: '{n} نتیجهٔ اول. برای دیدن بقیه دقیق‌تر بنویس.', searchNote: 'داخل پوشه‌هایی مثل node_modules و .venv جستجو نمی‌شود.',
    emptyFolder: 'این پوشه خالی است.', nothingFound: 'فایلی با این اسم پیدا نشد.', trashEmpty: 'سطل زباله خالی است.',
    conflictOne: '«{name}» از قبل اینجا هست', conflictMany: '{n} مورد از قبل اینجا هستند', conflictText: 'اگر جایگزین کنی، قبلی به سطل زباله می‌رود و می‌توانی برش گردانی.',
    replace: 'جایگزین شود', keepBoth: 'هر دو بمانند', skip: 'رد شود',
    deleteTitle: '{n} مورد برای همیشه حذف شود؟', deleteText: 'این کار برگشت ندارد.', deleteDo: 'حذف کن',
    emptyTitle: 'سطل زباله خالی شود؟', emptyText: '{n} مورد برای همیشه پاک می‌شود. فایل‌هایی که از دیسک‌های دیگر دور انداخته‌ای هم جزوشان است.', emptyDo: 'خالی کن',
    'job-copy': 'کپی {n} مورد', 'job-move': 'انتقال {n} مورد', 'job-undo': 'برگرداندن {n} مورد', left: 'حدود {t} مانده', paused: 'متوقف شده', pause: 'توقف', resume: 'ادامه', stop: 'لغو',
    'did-copy': 'کپی برگشت خورد', 'did-move': 'انتقال برگشت خورد', 'did-rename': 'اسم قبلی برگشت', 'did-trash': 'فایل‌ها برگشتند', 'did-new-folder': 'پوشهٔ تازه برداشته شد', nothingToUndo: 'کاری برای برگرداندن نیست',
    trashed: '{n} مورد به سطل زباله رفت', cancelled: 'لغو شد. فایل نیمه‌کاره‌ای نماند.', pathCopied: 'مسیر کپی شد',
    health: 'سلامت دیسک', 'h-reading': 'در حال خواندن وضعیت دیسک', 'h-hdd': 'هارد', 'h-ssd': 'اس‌اس‌دی',
    'h-is-note': 'نشانهٔ خرابی ندارد', 'h-is-watch': 'حواست به این دیسک باشد', 'h-is-bad': 'فایل‌های این دیسک در خطرند',
    'h-facts': 'وضعیت سخت‌افزار', 'h-hours': 'کارکرد', 'h-temperature': 'دما', 'h-degrees': '{n} درجه', 'h-no-temperature': 'دیسک عدد درستی نمی‌دهد',
    'h-life': 'عمر باقی‌مانده', 'h-percent': '{n}٪', 'h-reallocated': 'سکتور جایگزین‌شده', 'h-unreadable': 'سکتور خوانده‌نشدنی',
    'h-log': 'خطای خواندن از زمان روشن شدن', 'h-log-closed': 'سیستم به این کاربر نشان نمی‌دهد', 'h-since': 'زیر نظر از',
    'h-volumes': 'فایل‌سیستم', 'h-check': 'بررسی', 'h-repair': 'تعمیر', 'h-rescue': 'نجات فایل‌ها', 'h-show': 'نشان بده',
    'h-checking': 'در حال کار، دیسک را جدا نکن', 'h-fs-good': 'خطایی ندارد', 'h-fs-bad': 'خطا دارد', 'h-fs-unknown': 'هنوز بررسی نشده',
    'h-check-title': 'فایل‌سیستم «{name}» بررسی شود؟', 'h-check-text': 'فقط می‌خواند و چیزی را عوض نمی‌کند. دیسک چند لحظه جدا و دوباره وصل می‌شود، پس فایل‌های بازش را ببند. این دستور اجرا می‌شود:',
    'h-repair-title': '«{name}» تعمیر شود؟', 'h-repair-text': 'روی دیسک می‌نویسد و ممکن است فایل‌های آسیب‌دیده را کنار بگذارد. اگر فایل مهمی داری، اول «نجات فایل‌ها» را بزن. این دستور اجرا می‌شود:',
    'h-repair-ntfs': 'این ابزار فقط مشکل‌های سادهٔ NTFS را درست می‌کند. تعمیر کامل را فقط ویندوز با chkdsk انجام می‌دهد. این دستور اجرا می‌شود:',
    'h-repaired': 'تعمیر تمام شد', 'h-not-repaired': 'تعمیر کامل نشد و هنوز خطا دارد',
    'h-rescue-title': 'فایل‌های «{name}» کجا کپی شوند؟', 'h-rescue-text': 'اول فایل‌های سالم کپی می‌شوند، بعد فایل‌هایی که بخشی از آن‌ها خراب است. از دیسک خراب فقط خوانده می‌شود. اگر وسطش قطع کنی، دفعهٔ بعد ادامه می‌دهد.',
    'h-rescue-nowhere': 'دیسک دیگری وصل نیست. یک دیسک سالم وصل کن و دوباره امتحان کن.', 'h-rescue-to': '{name}، {free} خالی', 'h-rescue-started': 'نجات فایل‌ها شروع شد',
    'h-rescued': '{n} فایل نجات پیدا کرد', 'h-rescued-all': 'همهٔ فایل‌ها سالم کپی شدند.', 'h-rescued-some': '{damaged} فایل ناقص ذخیره شد و {lost} مورد خوانده نشد. فهرستشان در pro-file-rescue.txt است.',
    'h-surface': 'اسکن سطح دیسک', 'h-surface-text': 'دیسک خوانده می‌شود تا جاهای کند و خراب پیدا شوند. چیزی روی آن نوشته نمی‌شود. شاید سیستم رمز بخواهد.',
    'h-quick': 'اسکن سریع', 'h-full': 'اسکن کامل', 'h-again': 'اسکن دوباره', 'h-starting': 'منتظر اجازهٔ سیستم', 'h-good': 'سالم', 'h-slow': 'کند', 'h-bad': 'خراب',
    'h-scan-running': '{done} از {all}، {speed} در ثانیه، حدود {left} مانده', 'h-scan-good': 'جای کند یا خرابی پیدا نشد.', 'h-scan-slow': 'جای خرابی پیدا نشد، ولی {n} جا کند بود.',
    'h-scan-bad': '{n} از دیسک خوانده نمی‌شود.', 'h-scan-files': 'این فایل‌ها روی جاهای خراب‌اند:', 'h-scan-unknown': 'این فایل‌سیستم نمی‌گوید کدام فایل‌ها روی جاهای خراب‌اند، یا دیسک وصل نیست.',
    'f-failing': 'خود دیسک می‌گوید به‌زودی از کار می‌افتد', 'a-failing': 'همین حالا فایل‌ها را نجات بده و دیسک را عوض کن.',
    'f-growing': 'خرابی بیشتر شده: {n} مورد تازه', 'a-growing': 'دیسکی که خرابی‌اش زیاد می‌شود معمولاً زود از کار می‌افتد. فایل‌ها را نجات بده.',
    'f-pending': '{n} سکتور خوانده نمی‌شود', 'a-pending': 'فایل‌هایی که آنجا هستند شاید دیگر باز نشوند. اول فایل‌ها را نجات بده.',
    'f-uncorrectable': '{n} سکتور قابل اصلاح نیست', 'a-uncorrectable': 'خواندن این جاها می‌تواند کپی را چند ثانیه نگه دارد. نگذار این دیسک تنها نسخهٔ فایل‌هایت باشد.',
    'f-reallocated': '{n} سکتور خراب با سکتور یدکی عوض شده', 'a-reallocated': 'اگر این عدد ثابت بماند مشکلی نیست. اگر زیاد شود خبرت می‌کنم.',
    'f-reported': 'خواندن {n} بار شکست خورده', 'a-reported': 'این عدد از ابتدای عمر دیسک است و شاید قدیمی باشد.',
    'f-cable': '{n} خطای انتقال', 'a-cable': 'معمولاً از کابل یا درگاه است، نه خود دیسک.',
    'f-worn': 'فقط {n}٪ از عمر این اس‌اس‌دی مانده', 'a-worn': 'به فکر عوض کردنش باش.',
    'f-hot': 'دمای دیسک {n} درجه است', 'a-hot': 'گرمای زیاد عمر دیسک را کم می‌کند. جریان هوا را بررسی کن.',
    'f-fs-errors': 'فایل‌سیستم «{name}» {n} خطا ثبت کرده', 'a-fs-errors': 'باید در حالی که جداست بررسی و تعمیر شود.',
    'f-read-only': '«{name}» فقط‌خواندنی شده', 'a-read-only': 'سیستم معمولاً بعد از دیدن خطا این کار را می‌کند تا چیزی خراب‌تر نشود.',
    'f-full': '«{name}» {n}٪ پر است', 'a-full': 'دیسک تقریباً پر کند می‌شود و کپی‌ها نیمه‌کاره می‌مانند.',
    'f-no-smart': 'این دیسک وضعیتش را گزارش نمی‌کند', 'a-no-smart': 'بعضی فلش‌ها و قاب‌های USB این‌طورند. اسکن سطح هنوز کار می‌کند.',
    'f-strays': 'این پوشه‌ها شبیه دیسک‌اند ولی دیسک نیستند', 'a-strays': 'احتمالاً برنامه‌ای وقتی دیسک وصل نبوده داخلشان نوشته و جای دیسک سیستم را گرفته‌اند. نگاهشان کن، خودم پاکشان نمی‌کنم.',
    'l-system': 'سیستم روی این است و در حال کار تعمیر نمی‌شود', 'l-rescue-first': 'تعمیر قفل است. اول فایل‌ها را نجات بده', 'l-no-tool': 'ابزار تعمیر این فایل‌سیستم روی سیستمت نیست',
    'job-rescue': 'نجات فایل‌ها', 'e-busy': 'دیسک در حال استفاده است. فایل‌های بازش را ببند', 'e-unsupported': 'این بخش هنوز برای این سیستم‌عامل ساخته نشده',
    closeBusy: 'یک کار هنوز تمام نشده', closeBusyText: 'اگر الان ببندی، همان کار لغو می‌شود.', closeStop: 'لغو و بستن', closeWait: 'صبر می‌کنم',
    notPortable: 'این اسم روی ویندوز باز نمی‌شود', problems: '{n} مشکل پیش آمد',
    folder: 'پوشه', file: 'فایل', image: 'عکس', video: 'فیلم', audio: 'صدا', code: 'کد', web: 'وب', data: 'داده', text: 'متن', doc: 'سند', sheet: 'صفحه‌گسترده', slides: 'ارائه', pdf: 'PDF', archive: 'فشرده', font: 'فونت', other: 'فایل', special: 'فایل ویژه', broken: 'لینک شکسته',
    where: 'جا', created: 'ساخته شده', mode: 'مجوز', link: 'لینک به', measuring: 'در حال محاسبه', files: '{size} در {n} فایل', truncated: 'فقط بخش اول نشان داده شده است.', noPreview: 'برای این نوع فایل پیش‌نمایش نداریم.', from: 'از',
    'e-not-found': 'دیگر اینجا نیست', 'e-denied': 'اجازهٔ دسترسی نداری', 'e-exists': 'چیزی با همین اسم آنجا هست', 'e-no-space': 'فضای دیسک کافی نیست', 'e-read-only': 'این دیسک فقط خواندنی است',
    'e-invalid-name': 'این اسم قابل قبول نیست', 'e-name-too-long': 'این اسم برای این دیسک خیلی بلند است', 'e-into-itself': 'پوشه را نمی‌شود داخل خودش گذاشت', 'e-no-trash': 'اینجا سطل زباله ندارد', 'e-cannot-undo': 'از سطل زبالهٔ خود سیستم استفاده کن',
    'e-original-kept': 'کامل منتقل نشد، پس اصل فایل سر جایش ماند', 'e-special': 'فایل ویژه است و کپی نشد', 'e-bad-request': 'مسیر درست نیست', 'e-other': 'انجام نشد',
    units: ['بایت', 'کیلوبایت', 'مگابایت', 'گیگابایت', 'ترابایت'], seconds: '{n} ثانیه', minutes: '{n} دقیقه', hours: '{n} ساعت',
  },
  en: {
    places: 'Favorites', disks: 'Disks', home: 'Home', desktop: 'Desktop', documents: 'Documents', downloads: 'Downloads',
    pictures: 'Pictures', music: 'Music', videos: 'Movies', trash: 'Trash', root: 'System disk',
    back: 'Back', forward: 'Forward', up: 'Parent folder', tiles: 'Icons', list: 'List', cols: 'Columns', search: 'Search', options: 'Options',
    name: 'Name', time: 'Modified', size: 'Size', kind: 'Kind', newTab: 'New tab', closeTab: 'Close tab',
    close: 'Close', minimize: 'Minimize', maximize: 'Zoom', eject: 'Eject disk',
    open: 'Open', openTab: 'Open in new tab', look: 'Quick Look', info: 'Get info', rename: 'Rename', cut: 'Cut', copy: 'Copy',
    paste: 'Paste', duplicate: 'Duplicate', copyPath: 'Copy path', toTrash: 'Move to Trash', deleteNow: 'Delete permanently',
    newFolder: 'New folder', newFolderName: 'New folder', terminal: 'Open terminal', selectAll: 'Select all', refresh: 'Refresh',
    undo: 'Undo', restore: 'Put back', emptyTrash: 'Empty Trash', cancel: 'Cancel', ok: 'OK',
    showHidden: 'Show hidden files', theme: 'Appearance', auto: 'Same as system', light: 'Light', dark: 'Dark', language: 'فارسی',
    items: '{n} items', selected: '{n} of {all} selected', free: '{size} free', found: '{n} results', searching: 'Searching, {n} results so far',
    limited: 'First {n} results. Type more to narrow it down.', searchNote: 'Folders like node_modules and .venv are not searched.',
    emptyFolder: 'This folder is empty.', nothingFound: 'No file with that name.', trashEmpty: 'The Trash is empty.',
    conflictOne: '“{name}” is already here', conflictMany: '{n} items are already here', conflictText: 'If you replace, the old one goes to the Trash and can come back.',
    replace: 'Replace', keepBoth: 'Keep both', skip: 'Skip',
    deleteTitle: 'Delete {n} items permanently?', deleteText: 'You cannot undo this.', deleteDo: 'Delete',
    emptyTitle: 'Empty the Trash?', emptyText: '{n} items will be deleted permanently, including what you threw away on other disks.', emptyDo: 'Empty',
    'job-copy': 'Copying {n} items', 'job-move': 'Moving {n} items', 'job-undo': 'Putting back {n} items', left: 'about {t} left', paused: 'Paused', pause: 'Pause', resume: 'Resume', stop: 'Cancel',
    'did-copy': 'Copy undone', 'did-move': 'Move undone', 'did-rename': 'Rename undone', 'did-trash': 'Files put back', 'did-new-folder': 'New folder removed', nothingToUndo: 'Nothing to undo',
    trashed: '{n} items moved to the Trash', cancelled: 'Cancelled. No partial file was left.', pathCopied: 'Path copied',
    health: 'Disk health', 'h-reading': 'Reading the state of the disk', 'h-hdd': 'Hard disk', 'h-ssd': 'SSD',
    'h-is-note': 'No signs of damage', 'h-is-watch': 'Keep an eye on this disk', 'h-is-bad': 'Files on this disk are at risk',
    'h-facts': 'Hardware', 'h-hours': 'In use for', 'h-temperature': 'Temperature', 'h-degrees': '{n} °C', 'h-no-temperature': 'The disk reports an impossible number',
    'h-life': 'Life left', 'h-percent': '{n}%', 'h-reallocated': 'Replaced sectors', 'h-unreadable': 'Unreadable sectors',
    'h-log': 'Read errors since startup', 'h-log-closed': 'The system does not show this to your user', 'h-since': 'Watched since',
    'h-volumes': 'File systems', 'h-check': 'Check', 'h-repair': 'Repair', 'h-rescue': 'Rescue files', 'h-show': 'Show',
    'h-checking': 'Working. Do not unplug the disk', 'h-fs-good': 'No errors', 'h-fs-bad': 'Has errors', 'h-fs-unknown': 'Not checked yet',
    'h-check-title': 'Check the file system of “{name}”?', 'h-check-text': 'This only reads and changes nothing. The disk is unmounted for a moment, so close its files first. This command runs:',
    'h-repair-title': 'Repair “{name}”?', 'h-repair-text': 'This writes to the disk and may set damaged files aside. If anything on it matters, rescue the files first. This command runs:',
    'h-repair-ntfs': 'This tool only fixes simple NTFS problems. A full repair needs chkdsk on Windows. This command runs:',
    'h-repaired': 'Repair finished', 'h-not-repaired': 'The repair is incomplete, errors remain',
    'h-rescue-title': 'Where should the files of “{name}” go?', 'h-rescue-text': 'Healthy files are copied first, partly damaged ones after that. The sick disk is only read. If you stop, it continues next time.',
    'h-rescue-nowhere': 'No other disk is connected. Connect a healthy one and try again.', 'h-rescue-to': '{name}, {free} free', 'h-rescue-started': 'Rescue started',
    'h-rescued': '{n} files rescued', 'h-rescued-all': 'Every file was copied whole.', 'h-rescued-some': '{damaged} files are incomplete and {lost} could not be read. They are listed in pro-file-rescue.txt.',
    'h-surface': 'Surface scan', 'h-surface-text': 'Reads the disk to find slow and bad places. Nothing is written to it. The system may ask for your password.',
    'h-quick': 'Quick scan', 'h-full': 'Full scan', 'h-again': 'Scan again', 'h-starting': 'Waiting for permission', 'h-good': 'Good', 'h-slow': 'Slow', 'h-bad': 'Bad',
    'h-scan-running': '{done} of {all}, {speed} per second, about {left} left', 'h-scan-good': 'No slow or bad places found.', 'h-scan-slow': 'No bad places, but {n} were slow.',
    'h-scan-bad': '{n} of the disk cannot be read.', 'h-scan-files': 'These files lie on bad places:', 'h-scan-unknown': 'This file system does not tell which files lie on bad places, or it is not mounted.',
    'f-failing': 'The disk itself expects to fail soon', 'a-failing': 'Rescue the files now and replace the disk.',
    'f-growing': 'The damage has grown by {n}', 'a-growing': 'A disk with growing damage usually fails soon. Rescue the files.',
    'f-pending': '{n} sectors cannot be read', 'a-pending': 'Files there may no longer open. Rescue the files first.',
    'f-uncorrectable': '{n} sectors cannot be corrected', 'a-uncorrectable': 'Reading them can hold up a copy for seconds. Do not keep the only copy of anything here.',
    'f-reallocated': '{n} bad sectors were replaced by spare ones', 'a-reallocated': 'Fine as long as the number stays the same. You will be told if it grows.',
    'f-reported': 'Reading has failed {n} times', 'a-reported': 'Counted over the whole life of the disk, so this may be old.',
    'f-cable': '{n} transfer errors', 'a-cable': 'Usually the cable or the port, not the disk.',
    'f-worn': 'Only {n}% of this SSD’s life is left', 'a-worn': 'Plan to replace it.',
    'f-hot': 'The disk is at {n} °C', 'a-hot': 'Heat shortens its life. Check the air flow.',
    'f-fs-errors': 'The file system of “{name}” has recorded {n} errors', 'a-fs-errors': 'Check and repair it while it is not mounted.',
    'f-read-only': '“{name}” has become read-only', 'a-read-only': 'The system usually does this after an error, to prevent more damage.',
    'f-full': '“{name}” is {n}% full', 'a-full': 'A nearly full disk gets slow and copies stop halfway.',
    'f-no-smart': 'This disk does not report its state', 'a-no-smart': 'Some USB sticks and enclosures do not. The surface scan still works.',
    'f-strays': 'These folders look like disks but are not', 'a-strays': 'A program probably wrote there while the disk was missing, and they fill the system disk. Have a look; nothing is deleted for you.',
    'l-system': 'The system runs from this one, so it is not repaired while running', 'l-rescue-first': 'Repair is locked. Rescue the files first', 'l-no-tool': 'The repair tool for this file system is not installed',
    'job-rescue': 'Rescuing files', 'e-busy': 'The disk is in use. Close its files', 'e-unsupported': 'Not built for this operating system yet',
    closeBusy: 'Something is still running', closeBusyText: 'If you close now, it is cancelled.', closeStop: 'Cancel it and close', closeWait: 'Keep going',
    notPortable: 'Windows cannot open this name', problems: '{n} problems',
    folder: 'Folder', file: 'File', image: 'Image', video: 'Movie', audio: 'Audio', code: 'Code', web: 'Web', data: 'Data', text: 'Text', doc: 'Document', sheet: 'Spreadsheet', slides: 'Slides', pdf: 'PDF', archive: 'Archive', font: 'Font', other: 'File', special: 'Special file', broken: 'Broken link',
    where: 'Where', created: 'Created', mode: 'Permissions', link: 'Link to', measuring: 'Calculating', files: '{size} in {n} files', truncated: 'Only the first part is shown.', noPreview: 'No preview for this kind of file.', from: 'From',
    'e-not-found': 'It is no longer here', 'e-denied': 'You do not have access', 'e-exists': 'Something with this name is already there', 'e-no-space': 'Not enough space on the disk', 'e-read-only': 'This disk is read-only',
    'e-invalid-name': 'This name cannot be used', 'e-name-too-long': 'This name is too long for this disk', 'e-into-itself': 'A folder cannot go into itself', 'e-no-trash': 'There is no Trash here', 'e-cannot-undo': 'Use the system’s own Trash',
    'e-original-kept': 'Not everything moved, so the original stayed', 'e-special': 'Special file, not copied', 'e-bad-request': 'That path is not valid', 'e-other': 'That did not work',
    units: ['bytes', 'KB', 'MB', 'GB', 'TB'], seconds: '{n} s', minutes: '{n} min', hours: '{n} h',
  },
};

let lang = 'fa';
let numbers, day;

export function setLanguage(next) {
  lang = TEXT[next] ? next : 'fa';
  const locale = lang === 'fa' ? 'fa-IR' : 'en-GB';
  numbers = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  day = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' });
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === 'fa' ? 'rtl' : 'ltr';
}
setLanguage('fa');

export const language = () => lang;
export const num = n => numbers.format(n);
export const date = ms => day.format(ms);
export const t = (key, values = {}) =>
  TEXT[lang][key].replace(/\{(\w+)\}/g, (_, name) => (typeof values[name] === 'number' ? num(values[name]) : values[name]));

export function size(bytes) {
  let unit = 0;
  while (bytes >= 1000 && unit < 4) {
    bytes /= 1000;
    unit++;
  }
  return `${num(bytes)} ${TEXT[lang].units[unit]}`;
}

export function duration(seconds) {
  if (seconds < 60) return t('seconds', { n: Math.max(1, Math.round(seconds)) });
  if (seconds < 3600) return t('minutes', { n: Math.round(seconds / 60) });
  return t('hours', { n: Math.round(seconds / 360) / 10 });
}

export const errorText = failure => t(TEXT[lang][`e-${failure.code}`] ? `e-${failure.code}` : 'e-other');
export const missingKeys = () => [
  ...Object.keys(TEXT.fa).filter(k => !(k in TEXT.en)),
  ...Object.keys(TEXT.en).filter(k => !(k in TEXT.fa)),
];
