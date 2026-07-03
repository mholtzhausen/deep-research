pub fn remaining(used: usize, max: usize) -> usize {
    max.saturating_sub(used)
}

pub fn should_soft_warn(remaining: usize, max: usize) -> bool {
    if max == 0 {
        return false;
    }
    remaining > 0 && remaining <= max / 5
}

pub fn calls_to_execute(requested: usize, remaining_budget: usize) -> usize {
    requested.min(remaining_budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_never_underflows() {
        assert_eq!(remaining(25, 20), 0);
        assert_eq!(remaining(5, 20), 15);
    }

    #[test]
    fn soft_warn_at_twenty_percent() {
        assert!(!should_soft_warn(5, 20));
        assert!(should_soft_warn(4, 20));
        assert!(should_soft_warn(1, 20));
        assert!(!should_soft_warn(0, 20));
    }

    #[test]
    fn partial_dispatch_respects_budget() {
        assert_eq!(calls_to_execute(5, 2), 2);
        assert_eq!(calls_to_execute(3, 10), 3);
        assert_eq!(calls_to_execute(5, 0), 0);
    }
}
