<div dir="rtl">

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/auden-wordmark.svg">
  <img src="assets/brand/auden-wordmark-light.svg" alt="Auden" width="280">
</picture>

### אודן · Auden

**הנהלת חשבונות שולחנית לעסקים בישראל, בשפת Rust.**<br>
תוכנת חשבונות מקומית ואופליין: ספרים כפולים לחברות, ספר תקבולים ותשלומים חד צידי
לעצמאי, מסמכי מס מודפסים בעברית ודוחות שמנהל/ת החשבונות מריצים בכל חודש. כל עסק שומר
קובץ SQLite משלו, ושום דבר לא עוזב את המחשב.

<br>

<a href="#-התחלה-מהירה"><img src="https://img.shields.io/badge/🚀_Quick_Start-06B6D4?style=for-the-badge&logoColor=white" alt="Quick Start"></a>
<a href="#-תכונות"><img src="https://img.shields.io/badge/✨_Features-D98324?style=for-the-badge&logoColor=white" alt="Features"></a>
<a href="#-ארכיטקטורה"><img src="https://img.shields.io/badge/🧠_Architecture-0D1117?style=for-the-badge&logoColor=white" alt="Architecture"></a>
<a href="#-אפליקציית-הדסקטופ"><img src="https://img.shields.io/badge/🎮_Desktop_App-4B5563?style=for-the-badge&logoColor=white" alt="Desktop App"></a>

<br><br>

![Rust](https://img.shields.io/badge/Rust-2024_edition-000000?style=flat-square&logo=rust&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-bundled-003B57?style=flat-square&logo=sqlite&logoColor=white)
![Window](https://img.shields.io/badge/Window-GPUI-4B5563?style=flat-square)
![UI](https://img.shields.io/badge/UI-Hebrew_RTL-2E7D32?style=flat-square)
[<img src="https://img.shields.io/badge/📖_README-in_English-4B5563?style=flat-square" alt="README in English">](README.md)

</div>

---

## 📑 תוכן עניינים

<table>
<tr>
<td valign="top" width="33%">

**התחלה**
- [✨ תכונות](#-תכונות)
- [🧠 ארכיטקטורה](#-ארכיטקטורה)
- [🚀 התחלה מהירה](#-התחלה-מהירה)

</td>
<td valign="top" width="33%">

**שימוש יומיומי**
- [🎮 אפליקציית הדסקטופ](#-אפליקציית-הדסקטופ)
- [💻 זרימת עבודה בשורת הפקודה](#-זרימת-עבודה-בשורת-הפקודה)
- [🧱 מבנה הפרויקט](#-מבנה-הפרויקט)

</td>
<td valign="top" width="33%">

**מידע נוסף**
- [✅ מה בוצע ומה נשאר](#-מה-בוצע-ומה-נשאר)
- [🔧 מטריצת התצורה](#-מטריצת-התצורה)
- [💡 החלטות עיצוב ואמינות](#-החלטות-עיצוב-ואמינות)
- [🚧 מגבלות ידועות](#-מגבלות-ידועות)
- [📜 זכויות וקרדיטים](#-זכויות-וקרדיטים)

</td>
</tr>
</table>

---

## ✨ תכונות

<table>
<tr>
<td width="33%" valign="top">

### 🏢 מרשם העוסקים
המרשם `auden.db` מחזיק את רשימת העסקים: שם, מספר, סוג ומצב מע"מ. לכל עסק נפתח ספר משלו בקובץ `books/<number>.auden.db`, עם שרשרת מיגרציות עצמאית.

</td>
<td width="33%" valign="top">

### 📚 ספרים כפולים
תרשים חשבונות עם סוג, צד וסעיף דוח, פקודות יומן עם שורות מאוזנות, יתרות פתיחה לכל שנה, וסגירת שנה שמעבירה יתרות לשנה הבאה.

</td>
<td width="33%" valign="top">

### 🧾 שבעה סוגי מסמכים
חשבונית מס, חשבונית מס/קבלה, חשבון עסקה, תעודת משלוח, תעודת החזרה, הצעת מחיר והזמנה, עם הגדרות לכל סוג ב-`doctype`. הצעת מחיר או הזמנה מומרת לחשבונית; תעודת החזרה מפנה לתעודת המשלוח שלה; ביטול משאיר את המסמך ואת מספרו.

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 💳 קבלות והפקדות
קבלה מקבלת תשלומי מזומן, העברה, כרטיס או צ'ק, סוגרת מסמכים פתוחים ונרשמת ביומן אחרי ש-`doc settings` מגדיר את חשבון הלקוחות. הפקדות וביטוליהן שומרות שורותיהן, ו-`doc from-payment` מפיק חשבונית על תשלום דחוי.

</td>
<td width="33%" valign="top">

### 📊 דוחות כספיים
כרטסת, מאזן בוחן, רווח והפסד, מאזן, יתרות לקוחות וספקים, גיול, גיול חובות, מסמכים פתוחים ומסמכים לתשלום, מכירות לפי חודש, לקוח או פריט.

</td>
<td width="33%" valign="top">

### 🧮 דוחות מע"מ
מע"מ עסקאות ותשומות לחודש או לשנה, דוח השוואתי מול החודש הקודם או השנה שעברה, ויתרות מע"מ מצטברות מתחילת השנה.

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 💵 צד הקופה
ספר תקבולים ותשלומים חד צידי לעצמאי (פטור או מורשה) עם סיכומים חודשיים ושנתיים, כרטיסי פריטים וקבוצות עם מחירים ועלות, וכלי לתיקון תאריכי פרעון של צ'קים עם טבלת ביקורת.

</td>
<td width="33%" valign="top">

### 🏦 בנקים והתאמות
חשבונות בנק, דפי בנק שהוזנו שורה שורה או נקלטו מקובצי Excel ו-CSV, התאמת תנועה בספרים לשורה בדף, ביטול התאמה, ודוח התאמת בנק עם הפער.

</td>
<td width="33%" valign="top">

### 🛒 ספקים ויבוא
חשבוניות הוצאה של ספקים עם מע"מ תשומות, יתרות ספקים פתוחות, חשבונית עצמית לספק בחו"ל ורשימון יבוא.

</td>
</tr>
<tr>
<td width="33%" valign="top">

### 🔁 ריטיינרים ופרויקטים
ריטיינר חודשי קבוע ללקוח, שכל החשבוניות של החודש מופקות עבורו בהרצה אחת, ופרויקטים על מסמכים עם דוח רווח לפי פרויקט.

</td>
<td width="33%" valign="top">

### 👥 משתמשים, תפקידים וביקורת
סיסמאות PBKDF2-HMAC-SHA256 ב-600,000 סבבים, תפקידים עם חמש הרשאות בשם, משתמשים מושבתים וטבלת ביקורת אבטחה.

</td>
<td width="33%" valign="top">

### 🖨 הדפסה, PDF ו-CSV
מהחלון מסמכים מודפסים כ-PDF בגודל A4 (krilla, גופן Assistant מוטמע, עיצוב גליפים (shaping) עם rustybuzz, רצפים בסדר חזותי) עם עותק HTML. ב-CLI מייצאים חמישה דוחות ורשימת לקוחות ל-CSV; בחלון מייצאים ארבעה דוחות ושלוש תצוגות מכירות.

</td>
</tr>
</table>

---

## 🧠 ארכיטקטורה

ארבעה קרייטים בסביבת העבודה. `crates/core` הוא לוגיקה עסקית טהורה בלי IO, `crates/store` מחזיק את SQLite (סכמה, מיגרציות, repositories, הדפסה ורינדור PDF), `crates/cli` הוא הבינארי `auden` שקורא דגלים ומפעיל את השניים, ו-`crates/ui` הוא חלון ה-GPUI, מחוץ ל-default members כדי ש-`cargo test` יישאר קל.

בקשה אחת, משורת הפקודה אל הספר:

```sh
auden --book 513456780 doc add --type invoice --date 2026-12-29 --customer 1 \
      --line "Consulting|2|1500"

crates/cli     parse flags, open the registry, resolve books/513456780.auden.db
     |
     v
crates/store   open the book: foreign_keys on, WAL required, book migrations to version 28
     |
     v
crates/core    validate the kind and lines, VAT on the subtotal rounded half up, i64 agorot
     |
     v
crates/store   one immediate transaction: next number from document_counter,
               document and document_line rows, journal entry to the receivable,
               VAT and income accounts
```



---

## 🚀 התחלה מהירה

```bash
git clone https://github.com/Omer-Dahan/auden.git
cd auden
cargo test
cargo build --release -p auden-cli
export PATH="$PWD/target/release:$PATH"
auden --help
```



ספר ראשון, מתיקייה ריקה. הפקודות שלמטה הורצו מול גרסת הקוד שה-README הזה מתאר:

```bash
# a registry and the first business
auden business add --name "Alon Carpentry" --number 513456780 --type company

# sort codes classify accounts for the VAT report
auden --book 513456780 account sort-code --code 100 --name "Sales 18%" --class taxable_sales --rate 18
auden --book 513456780 account sort-code --code 200 --name "Customers" --class outside
auden --book 513456780 account sort-code --code 300 --name "Cash" --class outside
auden --book 513456780 account sort-code --code 400 --name "VAT output" --class outside

# four accounts, then tell documents where to post
auden --book 513456780 account add --code 1000 --name "Customers" --type asset --sort-code 200
auden --book 513456780 account add --code 1100 --name "Cash" --type asset --sort-code 300
auden --book 513456780 account add --code 2000 --name "VAT output" --type liability --sort-code 400
auden --book 513456780 account add --code 4000 --name "Income" --type income --sort-code 100
auden --book 513456780 doc settings --vat-rate 18 \
      --receivable 1000 --vat-account 2000 --income 4000 --cash 1100

# a customer, an invoice, and a receipt that closes it
auden --book 513456780 customer add --name "Dana Levi" --type customer
auden --book 513456780 doc add --type invoice --date 2026-12-29 --customer 1 \
      --line "Consulting|2|1500"
auden --book 513456780 receipt add --date 2026-12-29 --customer 1 \
      --pay "cash|3540" --close "invoice|1|3540"

# the trial balance with opening balances
auden --book 513456780 report trial-balance --from 2026-01-01 --to 2026-12-31 --opening
```



- הפקודות האלה כותבות `auden.db` ואת `books/513456780.auden.db` בתיקייה הנוכחית.
- דוח מע"מ מסווג כל חשבון שנרשמו אליו תנועות בתקופה לפי קוד המיון שלו, ולכן הספר צריך את הקודים שלמעלה לפני ש-`report vat` רץ.
- נכון לכתיבת שורות אלו, `cargo test` מדווח על 180 בדיקות עוברות.

---

## 🎮 אפליקציית הדסקטופ

```sh
cargo build -p auden-ui
```



בניית החלון דורשת את ספריות המערכת של GPUI; `docs/gpui-feasibility.md` מתעד איך חבילות הפיתוח (קובצי כותרות) נפרסו לתיקיית sysroot של המשתמש במכונה בלי גישת root.

<table>
<tr>
<td width="50%" align="center">

**מסך הבחירה**

![מסך הבחירה](docs/screenshots/launcher.png)

</td>
<td width="50%" align="center">

**הדשבורד של העסק**

![הדשבורד של העסק](docs/screenshots/dashboard.png)

</td>
</tr>
</table>

שתי התמונות צולמו מנתוני הדוגמה של `crates/ui/tools/screenshot.sh`.

- החלון נפתח במסך בחירה של כל העסקים: כרטיסים עם היתרה הפתוחה ומספר המסמכים הפתוחים, חיפוש, "עוסק חדש", ותפריט "…" לכל כרטיס לעריכה ולמחיקה.
- כניסה לעסק פותחת את סביבת העבודה שלו בדשבורד: יתרה פתוחה, מסמכים שעבר מועדם, הכנסות החודש, מע"מ לתשלום, ופעולות מהירות לחשבונית או קבלה חדשה.
- פס קטגוריות אופקי אחד עובר בראש המסך, בסדר התפריטים המקובל. קטגוריה פותחת את הפקודות שלה; עמודים שבנויים נפתחים, ושאר העמודים מוצגים עמומים עם "בקרוב".
- המסכים עד כה: מסך הבחירה, דשבורד, לקוחות, מסמכים וטופס חשבונית חדשה, קבלות, חשבוניות הוצאה, דוחות מכירות, דוחות, כרטסת, הפקדות, בנק והגדרות.
- עמוד הכרטסת מציג חשבון אחד או טווח חשבונות לתקופה, פותח את פקודת היומן שמאחורי שורה, מייצא ל-CSV ומדפיס.
- עמוד ההפקדות רושם הפקדות של הצ'קים והמזומן שמחכים בקופה, מבטל אותן ומפקיד מחדש, ומציג את הצ'קים כשאלה שמועדם עבר ראשונים. תאריך פירעון מתקנים מהמקלדת, עם אזהרה אם הצ'ק כבר הופקד.
- עמוד הבנק מציג את דף הבנק מול יתרת הספרים: קולטים קובץ דף בנק מהחלון, מאשרים הצעות התאמה ב-Enter, מתאימים שורה ידנית או רושמים ממנה פקודת יומן, מבטלים התאמה עם סיבה, ומייצאים את דוח ההתאמה ל-CSV. את חשבון הבנק עצמו עדיין מגדירים ב-`auden bank add`.
- הכול בעברית ומימין לשמאל; `AUDEN_THEME=dark` מחליף את הצבעים ו-`AUDEN_DIR=ltr` הופך את הכיוון לבדיקות פריסה.
- הדפסת מסמך ל-HTML ול-PDF קיימת רק בחלון; ב-CLI אין פקודת הדפסה. החלון גם מייצא ארבעה דוחות ושלוש תצוגות מכירות כ-CSV.
- `crates/ui/tools/screenshot.sh` (צריך `xvfb-run` ו-`ffmpeg`) מצייר כל עמוד על שרת X מדומה לקובץ PNG, עם נתוני דוגמה כש-`AUDEN_DEMO=1`:

```bash
AUDEN_DEMO=1 sh crates/ui/tools/screenshot.sh target/launcher.png light launcher
```



---

## 💻 זרימת עבודה בשורת הפקודה

הבינארי `auden` מכסה הנהלת חשבונות, דוחות וייצוא. `auden --help` מציג את 26 קבוצות הפקודות; המסלול הרגיל בחודש:

- `auden business add` רושם עסק, ואז `auden book init` או פקודת ה-<code dir="ltr">--book</code> הראשונה יוצרת את קובץ הספר.
- `auden doc add` מפיק מסמך. `doc convert` הופך הצעת מחיר או הזמנה לחשבונית, `doc open` מציג מסמכים פתוחים וזכות שלא נוצלה של לקוח, `doc close-manual` סוגר מסמך ידנית ו-`doc reopen` מבטל סגירה, ו-`doc credit` מפיק חשבונית זיכוי בסכום באגורות.
- `auden receipt add --pay ... --close ...` קולט כסף וסוגר את המסמכים שהוא משלם.
- `auden expense add` קולט חשבונית ספק עם מע"מ תשומות; `self-invoice add` ו-`import-decl add` מכסים ספקים בחו"ל ורשימוני יבוא.
- `auden bank add` מגדיר חשבון בנק ואת חשבון הספר שלו; `auden bank import <bank|branch|number> --file <file> [--preview]` קולט קובץ דף בנק (xls, xlsx או טקסט מופרד), `bank undo <intake>` מסיר את מה שנקלט, `bank match` מתאים שורה לתנועה בספרים, ו-`report bank-recon` מראה מה עוד לא הותאם.
- `auden item add`, `item group` ו-`item show` שומרים כרטיסי פריטים, קבוצות, מחירים ועלות.
- `auden retainer run --year 2026 --month 12` מפיק את החשבוניות התקופתיות של אותו חודש.
- `auden report vat --year 2026 --month 12` מדפיס את דוח המע"מ; `export pnl --from 2026-01-01 --to 2026-12-31 --csv <file>` כותב דוח ל-CSV.
- `auden backup create --to <dir>` כותב עסק אחד לקובץ אחד באמצעות `VACUUM INTO`; `backup restore` מוסיף אותו לרשימת עוסקים, ו-`backup list` ו-`backup verify` בודקים מה קיים. גיבויים ישנים בתבנית תיקייה עדיין נקראים.
- `auden --book <number> backup create --to <dir> --protected` יוצר קובץ לשליחה, למשל לרואה החשבון: קובץ zip מוצפן ב-AES-256 שאפשר לפתוח עם הסיסמה ב-7-Zip או ב-WinRAR. הסיסמה נקראת מהקלט, פעמיים, ונדרשים לפחות 8 תווים. שם העסק נמצא רק בתוך התוכן המוצפן; בשם הקובץ יש תאריך ומספר עסק. `backup verify` ו-`backup restore` מבקשים את הסיסמה.
- `auden --book <number> maintenance foreign-export --to <dir>` כותב חשבונות, כרטיסים, פריטים ופקודות יומן לתוכנה אחרת. בממשק הדסקטופ אותו ייצוא נמצא בתפריט תחזוקה.

העזרה, ההנחיות והודעות השגיאה ב-CLI בעברית, כמו החלון. דגל סוג המסמך מקבל גם את השמות בעברית וגם את הכינויים באנגלית (`invoice`, `invoice-receipt`, `proforma`, `delivery`, `return`, `quote`, `order`).

---

## ✅ מה בוצע ומה נשאר

המוצר בנוי סביב ספר אחד לכל עסק. הרשימה שלמטה מתארת איפה הוא עומד ומה עוד פתוח; לכל פריט בבוצע יש פקודות CLI ובדיקות במאגר, והפריטים שב"עדיין לא נבנה" ממתינים למי שירים את הכפפה.

<table>
<tr>
<td valign="top" width="50%">

### בוצע

- מרשם עוסקים, קובץ ספר לכל עסק, שרשראות מיגרציות
- תרשים חשבונות, פקודות יומן, יתרות פתיחה, סגירת שנה
- שבעה סוגי מסמכים, המרה, סגירת מסמכים פתוחים, ביטול
- חשבוניות זיכוי, קבלות, הפקדות, הגדרות סוגי מסמכים
- כרטיסי לקוחות וספקים, פרטי קשר ותנאי תשלום
- כרטיסי פריטים, קבוצות, מחירים ועלות
- דוחות כספיים: כרטסת, מאזן בוחן, רווח והפסד, מאזן, גיול, יתרות, מסמכים פתוחים ומסמכים לתשלום, מכירות
- דוחות מע"מ: חודש או שנה, השוואתי, יתרות מצטברות
- ניכוי מס במקור בקבלות ובתשלומים לספקים לפי השיעור בכרטיס, עם דוח לכל צד
- ספר תקבולים ותשלומים חד צידי, ספר קופה, תיקון תאריכי פרעון
- חשבונות בנק, דפי בנק, קליטת Excel ו-CSV, התאמות
- חשבוניות הוצאה של ספקים, חשבונית עצמית, רשימון יבוא
- ריטיינרים ופרויקטים עם דוח לפי פרויקט
- משתמשים, תפקידים וטבלאות ביקורת
- גיבוי ושחזור ב-VACUUM INTO, ייצוא CSV
- ממשק הדסקטופ: מסך בחירה, דשבורד, לקוחות, מסמכים וטופס חשבונית חדשה, קבלות, חשבוניות הוצאה, דוחות מכירות, דוחות, כרטסת, הפקדות וצ'קים, הגדרות, דפי בנק והתאמות
- הדפסת מסמך ל-PDF ול-HTML מהחלון

</td>
<td valign="top" width="50%">

### עדיין לא נבנה

- חשבוניות ישראל: מספר הקצאה (הזדהות ואיפוס)
- שערי מט"ח: קליטה ועדכון
- רשימות איתחול ונתוני חברה: חברות, תקופות, מטבעות, מדינות
- תחזוקה: יבוא ויצוא מול תוכנות אחרות, העברת נתונים בין מחשבים, העברת שנה, יבוא כרטיסים מקובץ טקסט
- ממשק דסקטופ לשאר קבוצות הפקודות: ספר קופה, ריטיינרים, פרויקטים, פריטים, משתמשים ותפקידים, גיבוי, ייצוא, ניהול מסמכים
- אימות בנייה, רינדור וקלט ב-Windows
- התחברות ואכיפת הרשאות; שורות ביקורת לעריכת יתרות פתיחה ולשינוי הגדרות מהחלון

</td>
</tr>
</table>

**איך מצטרפים.** כל תחום הוא מודול ב-`crates/core` (לוגיקה עסקית), repository ב-`crates/store` (SQLite, מסמכים, הדפסה), קובץ אחד לכל קבוצת פקודות ב-`crates/cli`, ומסך ב-`crates/ui`. `cargo test` מריץ את הקרייטים שמוגדרים כברירת מחדל; קרייט הדסקטופ נבנה בנפרד עם `-p auden-ui`. פותחים issue על הפריט או על אי-התאמה שמצאתם, מוסיפים בדיקות ליד הקוד שמשנים, ושומרים על ממשק בעברית ומימין לשמאל.

---

## 🧱 מבנה הפרויקט

```sh
crates/
  core/      domain logic, no IO: accounts, journal, documents, receipts, VAT, aging, print pages
  store/     SQLite: registry, book, migrations (registry 2, book 28), repositories,
             HTML and PDF rendering, backup, CSV export
  cli/       the auden binary: command modules for 26 command groups
  ui/        GPUI desktop window, outside the default members: launcher, dashboard,
             screens, demo data, tools/screenshot.sh
assets/
  brand/     wordmark light and dark, mark, PNG and ICO icons
  fonts/     Assistant Regular and Bold, with OFL.txt
docs/        gpui-feasibility.md: building and rendering GPUI on a virtual display
tools/       brand_check.py, brand_render.py, brand_trace.py: artwork checks and export
```



---

## 🔧 מטריצת התצורה

| משתנה | קבוצה | מה זה עושה | ברירת מחדל |
|---|---|---|---|
| `AUDEN_DB` | נתונים | קובץ המרשם שהחלון פותח; <code dir="ltr">--db</code> גובר עליו | `auden.db` |
| `AUDEN_BOOK` | נתונים | מספר העסק שמשמש כש-`AUDEN_PAGE` מציין עמוד בסביבת העבודה; <code dir="ltr">--book</code> גובר עליו | אין (מסך הבחירה) |
| `AUDEN_DEMO` | הדגמה | `1` מחליף את קבצי הנתונים בנתוני דוגמה שנוצרים בתיקייה זמנית | לא מוגדר |
| `AUDEN_THEME` | מראה | `dark` לערכת הצבעים הכהה, כל ערך אחר בהיר | `light` |
| `AUDEN_DIR` | מראה | `ltr` לבדיקת פריסה משמאל לימין, כל ערך אחר מימין לשמאל | מימין לשמאל |
| `AUDEN_PAGE` | אוטומציה | עמוד בסביבת העבודה לכניסה ישירה (`launcher`, `home`, `customers` וכו') | מסך הבחירה |
| `AUDEN_SIZE` | אוטומציה | גודל החלון כ-`<width>x<height>`; מינימום 900x600 | `1024x700` |
| `AUDEN_DIALOG` | אוטומציה | פותח דיאלוג או מריץ מצב מתוסרט בעמוד: `add`, `invalid`, `detail`, `new`, `new-filled`, `new-issued`, `new-saved`, `menu`, `edit`, `delete`, שמות דוחות ותצוגות, `changed`, `saved`, `month` | לא מוגדר |
| `AUDEN_EXPORT_DIR` | ייצוא | תיקייה שבה החלון כותב קבצי CSV | `exports/` ליד המרשם |
| `GPUI_SYSROOT` | בנייה | sysroot של חבילות הפיתוח ש-`screenshot.sh` משתמש בו | `~/.cache/gpui-sysroot` |

ל-CLI יש שני דגלים גלובליים לבחירת נתונים: <code dir="ltr">--db &lt;file&gt;</code> (ברירת מחדל `auden.db`) ו-<code dir="ltr">--book &lt;number&gt;</code>.

---

## 💡 החלטות עיצוב ואמינות

- **כסף אף פעם לא float.** כל סכום הוא `i64` של אגורות, נקרא מטקסט שקלים עשרוני ונכתב חזרה לשקלים. סה"כ שורות, מע"מ על סכום הביניים של המסמך והקצאות מחושבים במספרים שלמים בלבד.
- **קובץ SQLite אחד לכל עסק, עם WAL נאכף.** למרשם ולכל ספר שרשראות מיגרציות נפרדות; פתיחת קובץ מריצה את השרשרת בתוך טרנזקציה מיידית, מסרבת לקובץ חדש מהבינארי, ונכשלת אם אי אפשר להפעיל WAL. מפתחות זרים דלוקים.
- **מספר מסמך לא מוחזר לשימוש.** `doc cancel` משאיר את המסמך ואת מספרו בספר, רושם מי ביטל ולמה ב-`audit_log`, ואם המסמך נרשם ביומן רושם גם פקודת יומן הפוכה. חשבונית זיכוי חלקית או מלאה היא פקודה נפרדת, `doc credit`.
- **התיקונים האלה נרשמים ביומן ביקורת.** תיקוני ספר קופה, שינוי תאריכי פרעון של צ'קים, התאמה וביטול התאמה בבנק, ביטולי מסמכים וסגירה או פתיחה ידנית של מסמך כותבים שורת ביקורת. עריכת יתרות פתיחה ושינוי הגדרות מהחלון אינם נשמרים בביקורת.
- **גיבויים עקביים.** `backup create` משתמש ב-`VACUUM INTO`, שקורא תמונת מצב אחת כולל מה שעדיין ב-WAL; שחזור לעולם לא דורס ספר קיים ולא נוגע במקור.
- **סיסמאות נשמרות עם קידומת סכימה.** PBKDF2-HMAC-SHA256 ב-600,000 סבבים (המינימום של OWASP לשיטה הזו), מלח אקראי לכל סיסמה, נשמרות כ-`pbkdf2-sha256$rounds$salt$hash`, ומושוות על פני כל הבתים כדי שזמן התגובה לא ידליף.
- **עימוד העברית נעשה בתוך התוכנה.** כותב ה-PDF שובר שורות, מפצל כל שורה לרצפים בסדר חזותי עם `unicode-bidi`, מעצב את הגליפים (shaping) עם `rustybuzz` ומטמיע את גופן Assistant, כך שה-PDF לא תלוי בגופנים שמותקנים אצל הקורא.
- **קבצי נתונים ישנים נפתחים במקומם.** קבצים שנכתבו תחת השם הקודם של המוצר מזוהים ליד הנתיב המבוקש ונפתחים במקום, בלי שינוי שם ובלי העתקה.
- **אין שרת ואין סנכרון.** כל פיצ'ר קורא וכותב קבצים מקומיים; אין רכיב שרת.

---

## 🚧 מגבלות ידועות

- **ממשק הדסקטופ מכסה חלק מהמוצר.** קיימים מסך הבחירה ועמודי העבודה, כולל חשבוניות הוצאה, עמוד הבנק וייצוא דוחות ל-CSV. כל שאר קבוצות הפקודות (ריטיינרים, פרויקטים, משתמשים ותפקידים, גיבוי, ייצוא לקובץ, ניהול מסמכים) זמינות רק ב-CLI.
- **הממשק רץ עד כה על Linux/X11 בלבד.** הוא נבנה ורונדר על שרת X מדומה; בנייה, רינדור וקלט (מקלדת ועכבר) ב-Windows טרם אומתו, כפי שכתוב ב-`docs/gpui-feasibility.md`. החלון כולל קובץ משאבים ל-Windows (`auden.rc`).
- **הממשק והודעות ה-CLI בעברית.** אין ממשק באנגלית ואין מתג תרגום.
- **משתמש אחד בכל פעם.** הקבצים הם SQLite פשוט עם WAL; אין שרת ואין נעילה בין מכונות.
- **מודל של בעלים יחיד.** אין התחברות: הספרים שייכים לבעלים אחד, וכל שורת ביקורת רושמת את משתמש מערכת ההפעלה (<code dir="ltr">USER</code> או <code dir="ltr">USERNAME</code>) ואת הערוץ שממנו הגיעה הפעולה (<code dir="ltr">ui</code>, <code dir="ltr">cli</code> או <code dir="ltr">mcp</code>). ערך של <code dir="ltr">--user</code> נשמר כתווית נוספת ולעולם אינו מחליף את משתמש מערכת ההפעלה. טבלאות המשתמשים והתפקידים הן תכונה עתידית ואינן נאכפות.
- **דוחות מע"מ קוראים רק את היומן.** שורות שהוזנו בספר תקבולים ותשלומים החד צידי מופיעות ב-`cash summary` ולא ב-`report vat`.
- **טרם הוענקו תנאים של קוד פתוח.** כל הזכויות שמורות למחבר; ראו "זכויות וקרדיטים" למטה.

---

## 📜 זכויות וקרדיטים

הקוד, השם אודן / Auden והגרפיקה ב-`assets/brand` שייכים למחבר. לא הוענקו למאגר תנאים של קוד פתוח; כל הזכויות שמורות.

גופן הממשק הוא Assistant (Regular ו-Bold), מבית The Amirim Project Authors. טקסט ה-OFL שלו, גרסה 1.1, נמצא ב-`assets/fonts/OFL.txt`.

</div>
