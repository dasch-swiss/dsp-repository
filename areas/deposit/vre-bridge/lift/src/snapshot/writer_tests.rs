//! The snapshot's lines: sorted and unique whatever order they were put in, and
//! read back as the bytes `write_to` writes.

use std::io::Read;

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

#[test]
fn the_reader_yields_the_written_bytes_through_any_buffer_size() {
    let mut snapshot = Snapshot::new(nn("urn:g"));
    let p = nn("urn:p");
    for o in ["a", "a longer literal than the buffer", ""] {
        snapshot.put(nn("urn:s").as_ref(), p.as_ref(), &Literal::new_simple_literal(o));
    }
    snapshot.finish();
    let expected = written(&snapshot);

    for size in [1, 7, 4096] {
        let mut reader = snapshot.reader();
        let mut read = Vec::new();
        let mut buf = vec![0; size];
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            read.extend_from_slice(&buf[..n]);
        }
        assert_eq!(String::from_utf8(read).unwrap(), expected, "buffer of {size}");
    }
}

#[test]
fn the_reader_of_an_empty_snapshot_yields_nothing() {
    let snapshot = Snapshot::new(nn("urn:g"));

    assert_eq!(snapshot.reader().read(&mut [0; 16]).unwrap(), 0);
}
