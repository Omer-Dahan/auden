use auden_core::business::{Business, BusinessNumber, BusinessType, VatStatus};
use auden_import::columns::{ColumnMapping, Entity, Field, signature};
use auden_import::table::{Sheet, read};
use auden_store::{BookDb, BusinessDb};
use tempfile::TempDir;

fn empty_book() -> (TempDir, BookDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    let number: BusinessNumber = "514000009".parse().unwrap();
    db.add_business(&Business {
        name: "בנייה בע\"מ".to_owned(),
        number: number.clone(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: VatStatus::Liable,
    })
    .unwrap();
    let book = db.open_book(&number).unwrap();
    (dir, book)
}

fn table(dir: &TempDir, name: &str, text: &str) -> Sheet {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    read(&path).unwrap().table().unwrap().clone()
}

#[test]
fn a_saved_template_maps_the_next_file_of_the_same_shape() {
    let (dir, book) = empty_book();
    let first = table(&dir, "a.csv", "מועד,כמה יצא\n05/03/2026,10\n");
    let mut mapping = ColumnMapping::propose(&first, Entity::Bank);
    mapping.set(0, Some(Field::Date));
    mapping.set(1, Some(Field::Amount));
    mapping.reversed = true;
    let key = signature(&first).unwrap();
    assert!(book.import_template_for(&key).unwrap().is_none());
    book.save_import_template("בנק", &key, &mapping.to_fields(&first))
        .unwrap();

    let second = table(
        &dir,
        "b.csv",
        "מועד,כמה יצא\n06/04/2026,20\n07/04/2026,30\n",
    );
    let saved = book
        .import_template_for(&signature(&second).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(saved.name, "בנק");
    assert_eq!(
        ColumnMapping::from_fields(&second, &saved.mapping).unwrap(),
        mapping
    );

    book.save_import_template("חדש", &key, &mapping.to_fields(&first))
        .unwrap();
    assert_eq!(book.import_template_for(&key).unwrap().unwrap().name, "חדש");
}
