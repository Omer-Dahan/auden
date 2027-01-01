//! The search for groups of open items that add up to one amount: a statement row against
//! several book lines, or several rows against one line. Bounded, so that it always ends.

use chrono::NaiveDate;

/// The most items in one combination.
pub const MAX_ITEMS: usize = 6;
/// The widest window a search accepts.
pub const MAX_SEARCH_DAYS: u32 = 60;
/// The most combinations reported for one target.
pub const MAX_CANDIDATES: usize = 20;
/// The most items searched for one target, the nearest in date first.
pub const MAX_POOL: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub date: NaiveDate,
    /// Signed agorot.
    pub amount: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub min_items: usize,
    /// No more than [`MAX_ITEMS`].
    pub max_items: usize,
    /// No more than [`MAX_SEARCH_DAYS`].
    pub window: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combination {
    /// Indexes into the pool, ascending.
    pub items: Vec<usize>,
    pub sum: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Best first: the sum nearest the target, then fewer items, then nearer dates.
    pub combinations: Vec<Combination>,
    /// False when a bound left something unsearched or unreported, so that no combination
    /// may be called the only one.
    pub complete: bool,
}

/// The combinations of `pool` dated within the window of `date` whose sum is in `sums`.
/// `target` is the amount the sums are ranked by.
pub fn combinations(
    date: NaiveDate,
    target: i64,
    sums: (i64, i64),
    pool: &[Item],
    bounds: Bounds,
) -> Found {
    let window = u64::from(bounds.window.min(MAX_SEARCH_DAYS));
    let max_items = bounds.max_items.min(MAX_ITEMS);
    let days = |index: usize| (pool[index].date - date).num_days().unsigned_abs();
    let mut near: Vec<usize> = (0..pool.len())
        .filter(|&index| days(index) <= window && pool[index].amount != 0)
        .collect();
    near.sort_by_key(|&index| (days(index), index));
    let cut = near.len() > MAX_POOL;
    near.truncate(MAX_POOL);

    // What the items from a position on can still add or take away.
    let mut up = vec![0_i128; near.len() + 1];
    let mut down = vec![0_i128; near.len() + 1];
    for at in (0..near.len()).rev() {
        let amount = i128::from(pool[near[at]].amount);
        up[at] = up[at + 1] + amount.max(0);
        down[at] = down[at + 1] + amount.min(0);
    }

    let mut search = Search {
        pool,
        near: &near,
        up: &up,
        down: &down,
        low: i128::from(sums.0),
        high: i128::from(sums.1),
        min_items: bounds.min_items.max(1),
        max_items,
        chosen: Vec::new(),
        found: Vec::new(),
    };
    search.from(0, 0);
    let mut found = search.found;
    found.sort_by_key(|combination| {
        (
            combination.sum.abs_diff(target),
            combination.items.len(),
            combination
                .items
                .iter()
                .map(|&index| days(index))
                .sum::<u64>(),
            combination.items.clone(),
        )
    });
    let complete = !cut && found.len() <= MAX_CANDIDATES;
    found.truncate(MAX_CANDIDATES);
    Found {
        combinations: found,
        complete,
    }
}

struct Search<'a> {
    pool: &'a [Item],
    near: &'a [usize],
    up: &'a [i128],
    down: &'a [i128],
    low: i128,
    high: i128,
    min_items: usize,
    max_items: usize,
    chosen: Vec<usize>,
    found: Vec<Combination>,
}

impl Search<'_> {
    fn from(&mut self, start: usize, sum: i128) {
        for at in start..self.near.len() {
            if sum + self.up[at] < self.low || sum + self.down[at] > self.high {
                return;
            }
            let index = self.near[at];
            let next = sum + i128::from(self.pool[index].amount);
            self.chosen.push(index);
            if self.chosen.len() >= self.min_items
                && (self.low..=self.high).contains(&next)
                && let Ok(sum) = i64::try_from(next)
            {
                let mut items = self.chosen.clone();
                items.sort_unstable();
                self.found.push(Combination { items, sum });
            }
            if self.chosen.len() < self.max_items {
                self.from(at + 1, next);
            }
            self.chosen.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::Days;

    use super::*;

    fn day(offset: u64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 1)
            .and_then(|date| date.checked_add_days(Days::new(offset)))
            .unwrap()
    }

    fn items(amounts: &[i64]) -> Vec<Item> {
        amounts
            .iter()
            .map(|&amount| Item {
                date: day(0),
                amount,
            })
            .collect()
    }

    const WIDE: Bounds = Bounds {
        min_items: 1,
        max_items: 100,
        window: 1000,
    };

    fn search(target: i64, pool: &[Item]) -> Found {
        combinations(day(0), target, (target, target), pool, WIDE)
    }

    #[test]
    fn at_most_six_items() {
        assert_eq!(search(600, &items(&[100; 6])).combinations.len(), 1);
        assert_eq!(search(700, &items(&[100; 7])).combinations, []);
    }

    #[test]
    fn nothing_outside_sixty_days() {
        let pool = [Item {
            date: day(61),
            amount: 100,
        }];
        assert_eq!(search(100, &pool).combinations, []);
        let pool = [Item {
            date: day(60),
            amount: 100,
        }];
        assert_eq!(search(100, &pool).combinations.len(), 1);
    }

    #[test]
    fn at_most_twenty_candidates_and_then_not_complete() {
        let found = search(100, &items(&[100; 25]));
        assert_eq!(found.combinations.len(), MAX_CANDIDATES);
        assert!(!found.complete);
        let found = search(100, &items(&[100; 20]));
        assert!(found.complete);
    }

    #[test]
    fn a_pool_too_large_is_not_complete() {
        let mut pool = items(&[7; MAX_POOL]);
        pool.extend(items(&[100]));
        assert!(!search(100, &pool).complete);
    }

    #[test]
    fn opposite_signs_and_a_range() {
        let found = search(70, &items(&[100, -30]));
        assert_eq!(found.combinations[0].items, [0, 1]);
        let found = combinations(day(0), 97, (97, 100), &items(&[60, 40]), WIDE);
        assert_eq!(found.combinations[0].sum, 100);
    }
}
