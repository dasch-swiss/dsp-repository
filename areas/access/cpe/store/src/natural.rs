use std::cmp::Ordering;

use rusqlite::Connection;

pub(crate) const NATSORT: &str = "NATSORT";

pub(crate) fn register(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_collation(NATSORT, natural_cmp)
}

pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, rest_x) = digit_run(x);
                let (n, rest_y) = digit_run(y);
                let order = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if order != Ordering::Equal {
                    return order;
                }
                (x, y) = (rest_x, rest_y);
            }
            (Some(p), Some(q)) => {
                let order = p.to_ascii_lowercase().cmp(&q.to_ascii_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                (x, y) = (&x[1..], &y[1..]);
            }
        }
    }
}

fn digit_run(s: &[u8]) -> (&[u8], &[u8]) {
    let end = s.iter().position(|b| !b.is_ascii_digit()).unwrap_or(s.len());
    let (run, rest) = s.split_at(end);
    let zeros = run.iter().take_while(|b| **b == b'0').count();
    (&run[zeros..], rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut items: Vec<&str>) -> Vec<&str> {
        items.sort_by(|a, b| natural_cmp(a, b));
        items
    }

    #[test]
    fn numbers_within_names_sort_by_value() {
        assert_eq!(
            sorted(vec!["l_10", "l_1a", "l_2", "l_1", "l_1b", "r_9"]),
            ["l_1", "l_1a", "l_1b", "l_2", "l_10", "r_9"]
        );
    }

    #[test]
    fn letters_compare_without_case_as_nocase_does() {
        assert_eq!(
            sorted(vec!["beta", "Alpha", "alpha", "Gamma"]),
            ["Alpha", "alpha", "beta", "Gamma"]
        );
    }

    #[test]
    fn leading_zeros_do_not_change_a_numbers_place() {
        assert_eq!(natural_cmp("p007", "p7"), Ordering::Equal);
        assert_eq!(natural_cmp("p007", "p8"), Ordering::Less);
        assert_eq!(natural_cmp("p010", "p9"), Ordering::Greater);
    }

    #[test]
    fn a_number_longer_than_any_integer_still_compares() {
        assert_eq!(
            natural_cmp("x99999999999999999999999", "x100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn the_collation_orders_a_query() {
        let conn = Connection::open_in_memory().expect("in-memory db");
        register(&conn).expect("the collation registers");
        conn.execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('l_10'), ('l_2'), ('l_1a');")
            .expect("the table fills");
        let mut statement = conn.prepare("SELECT v FROM t ORDER BY v COLLATE NATSORT").expect("prepares");
        let values: Vec<String> = statement
            .query_map([], |row| row.get(0))
            .expect("runs")
            .collect::<Result<_, _>>()
            .expect("reads");
        assert_eq!(values, ["l_1a", "l_2", "l_10"]);
    }
}
