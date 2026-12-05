//! Prints the link known-answer vectors as JSON.
//!   cargo run --example kat > interop/kat.json

fn main() {
    let vectors = hop::link::kat::generate();
    println!("{}", serde_json::to_string_pretty(&vectors).expect("vectors serialize"));
}
