// OpenAI, Apache-2.0. Attributed extraction from exec_cell/render.rs at
// 6b9826e3aa83b1a5947db50f4332cb9c65f1b340; original retained alongside.
// PrefixedBlock/ExecDisplayLayout are flattened into public constants.
// The head/tail row-budget calculation is specialized to already-wrapped OX
// physical rows. OX supplies width, source mapping and omission rendering.
pub const COMMAND_PREFIX: &str = "  │ ";
pub const OUTPUT_FIRST: &str = "  └ ";
pub const OUTPUT_NEXT: &str = "    ";
pub const COMMAND_CONTINUATIONS: usize = 2;
pub const OUTPUT_ROWS: usize = 5;
pub const USER_OUTPUT_ROWS: usize = 50;

pub fn head_tail(total: usize, max_rows: usize, omission_rows: usize) -> (usize, usize) {
    if total <= max_rows { return (total, 0); }
    let available = max_rows.saturating_sub(omission_rows);
    let head = available / 2;
    (head, available - head)
}

#[cfg(test)]
mod tests {
    #[test]
    fn omission_consumes_budget_before_head_tail() {
        assert_eq!(super::head_tail(20, 5, 1), (2, 2));
        assert_eq!(super::head_tail(20, 5, 3), (1, 1));
        assert_eq!(super::head_tail(20, 2, 3), (0, 0));
        assert_eq!(super::head_tail(2, 5, 1), (2, 0));
    }
}
