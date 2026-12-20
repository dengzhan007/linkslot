//! Print the LinkPlay Protocol V1 golden vectors as JSON.
//!
//! ```text
//! cargo run -p linkplay --example v1_vectors > crates/linkplay/tests/vectors/v1.json
//! ```

fn main() {
    print!("{}", linkplay::proto::v1::v1_vectors_json());
}
