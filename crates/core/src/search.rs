//! Locating movements (איתור תנועות) by their reference, description and amount. The period,
//! account and sort code narrow the rows before they get here.

/// Every filter that is given must match. A row always matches the empty filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextFilter {
    /// Part of the reference, ignoring letter case.
    pub reference: Option<String>,
    /// Part of the description, ignoring letter case.
    pub description: Option<String>,
    /// The exact amount in agorot, without a sign.
    pub amount: Option<i64>,
}

impl TextFilter {
    pub fn matches(&self, reference: &str, description: &str, amount: i64) -> bool {
        let contains = |text: &str, part: &Option<String>| {
            part.as_ref()
                .is_none_or(|part| text.to_lowercase().contains(&part.trim().to_lowercase()))
        };
        contains(reference, &self.reference)
            && contains(description, &self.description)
            && self.amount.is_none_or(|wanted| wanted == amount)
    }
}
