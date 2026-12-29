use auden_core::business::{Business, BusinessNumber, BusinessType};
use auden_store::{BusinessDb, HomeItem, HomeLayout, HomePreset, HomeSection, StoreError};
use tempfile::TempDir;

fn number() -> BusinessNumber {
    "514000009".parse().unwrap()
}

fn registry() -> (TempDir, BusinessDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = BusinessDb::open(dir.path().join("auden.db")).unwrap();
    db.add_business(&Business {
        name: "בנייה".to_owned(),
        number: number(),
        kind: BusinessType::Company,
        address: String::new(),
        phone: String::new(),
        email: String::new(),
        start_year: None,
        active: true,
        vat_status: BusinessType::Company.default_vat_status(),
    })
    .unwrap();
    (dir, db)
}

fn shown(items: &[HomeItem]) -> Vec<&str> {
    items
        .iter()
        .filter(|item| item.enabled)
        .map(|item| item.id)
        .collect()
}

#[test]
fn a_new_book_shows_the_default_cards_and_actions() {
    let (_dir, db) = registry();
    let layout = db.open_book(&number()).unwrap().home_layout().unwrap();
    assert_eq!(
        shown(&layout.cards),
        ["open_collect", "overdue", "income_month", "vat_due"]
    );
    assert_eq!(shown(&layout.actions), ["new_invoice", "new_receipt"]);
    assert_eq!(layout.cards.len(), HomeSection::Card.catalog().len());
    assert_eq!(layout.actions.len(), HomeSection::Action.catalog().len());
}

#[test]
fn each_preset_has_its_cards_and_actions() {
    let accountant = HomeLayout::preset(HomePreset::Accountant);
    assert_eq!(
        shown(&accountant.cards),
        ["open_collect", "vat_due", "income_month", "cheques_due"]
    );
    assert_eq!(
        shown(&accountant.actions),
        ["new_invoice", "new_receipt", "reports"]
    );

    let business = HomeLayout::preset(HomePreset::Business);
    assert_eq!(
        shown(&business.cards),
        ["open_collect", "overdue", "income_month", "top_debtors"]
    );
    assert_eq!(shown(&business.actions), ["new_invoice", "new_receipt"]);
}

#[test]
fn a_second_store_on_the_same_book_reads_the_saved_order() {
    let (_dir, db) = registry();
    let first = db.open_book(&number()).unwrap();
    let second = db.open_book(&number()).unwrap();
    let mut layout = first.home_layout().unwrap();
    layout
        .change(HomeSection::Card, "cheques_due", true, Some(1))
        .unwrap();
    layout
        .change(HomeSection::Card, "overdue", false, None)
        .unwrap();
    layout
        .change(HomeSection::Action, "new_receipt", true, Some(1))
        .unwrap();
    first.save_home_layout(&layout).unwrap();

    let saved = second.home_layout().unwrap();
    assert_eq!(saved, layout);
    assert_eq!(
        shown(&saved.cards),
        ["cheques_due", "open_collect", "income_month", "vat_due"]
    );
    assert_eq!(shown(&saved.actions), ["new_receipt", "new_invoice"]);
}

#[test]
fn unknown_ids_and_positions_are_refused_and_change_nothing() {
    let mut layout = HomeLayout::default();
    let error = layout
        .change(HomeSection::Card, "new_invoice", true, None)
        .unwrap_err();
    assert!(matches!(error, StoreError::UnknownHomeId(..)));
    assert!(error.to_string().starts_with("כרטיס לא מוכר: new_invoice"));
    assert!(matches!(
        layout.change(HomeSection::Action, "overdue", true, None),
        Err(StoreError::UnknownHomeId(..))
    ));
    for position in [0, 9] {
        assert!(matches!(
            layout.change(HomeSection::Card, "overdue", false, Some(position)),
            Err(StoreError::HomePosition(..))
        ));
    }
    assert_eq!(layout, HomeLayout::default());
}
