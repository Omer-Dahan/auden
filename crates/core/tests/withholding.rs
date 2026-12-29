use auden_core::customer::WithholdingRate;

fn rate(text: &str) -> WithholdingRate {
    text.parse().unwrap()
}

#[test]
fn withholds_the_card_rate_rounded_half_up() {
    assert_eq!(rate("5").withheld_from(118_000), 5_900);
    assert_eq!(rate("30").withheld_from(5), 2);
    assert_eq!(rate("0").withheld_from(118_000), 0);
    assert_eq!(rate("100").withheld_from(118_000), 118_000);
}

#[test]
fn finds_the_amount_before_withholding() {
    assert_eq!(rate("5").gross_of(112_100, 0), Some(118_000));
    assert_eq!(rate("0").gross_of(500, 900), Some(500));
    // 5 and 4 agorot both leave 3 at 30%, so what is being closed decides.
    assert_eq!(rate("30").gross_of(3, 5), Some(5));
    assert_eq!(rate("30").gross_of(3, 0), Some(4));
    assert_eq!(rate("100").gross_of(1, 0), None);
}
