//! Command-line entry point. Only wires the other crates together.

fn main() {}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_name_matches_the_app_name() {
        assert_eq!(env!("CARGO_BIN_NAME"), desilt_core::APP_NAME);
    }
}
