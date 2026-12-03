//! The `descant` binary. Subcommands arrive with the work packages that need them.

fn main() {
    println!("descant {}", env!("CARGO_PKG_VERSION"));
}
