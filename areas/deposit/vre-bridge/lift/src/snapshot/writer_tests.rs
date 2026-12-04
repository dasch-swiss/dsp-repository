//! The snapshot's lines: sorted and unique whatever order they were put in.

use oxigraph::model::Literal;

use super::writer::Snapshot;
use crate::model::nn;

fn written(snapshot: &Snapshot) -> String {
    let mut bytes = Vec::new();
    snapshot.write_to(&mut bytes).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn lines_put_out_of_order_and_twice_are_written_sorted_and_once() {
    let mut snapshot = Snapshot::new(nn("urn:g"));
    let p = nn("urn:p");
    for (s, o) in [("urn:z", "b"), ("urn:a", "b"), ("urn:z", "b"), ("urn:a", "a")] {
        snapshot.put(nn(s).as_ref(), p.as_ref(), &Literal::new_simple_literal(o));
    }
    snapshot.finish();

    assert_eq!(snapshot.len(), 3);
    assert_eq!(
        written(&snapshot),
        "<urn:a> <urn:p> \"a\" <urn:g> .\n<urn:a> <urn:p> \"b\" <urn:g> .\n<urn:z> <urn:p> \"b\" <urn:g> .\n"
    );
}
