-- A Book (b1) with one Page member (p1); p1 links to the Woodcut w1 through
-- `depicts`, so w1's page lists p1 as an incoming-links row.
INSERT INTO resources (id, class) VALUES ('b1', 'Book');
INSERT INTO resources (id, class) VALUES ('p1', 'Page');
INSERT INTO resources (id, class) VALUES ('w1', 'Woodcut');
INSERT INTO properties (resource_id, name, seq, value_type, value_text)
    VALUES ('w1', 'name', 0, 'text', 'Woodcut 1');
INSERT INTO properties (resource_id, name, seq, value_type, value_text)
    VALUES ('p1', 'name', 0, 'text', 'a1r');
INSERT INTO properties (resource_id, name, seq, value_type, target_id)
    VALUES ('p1', 'depicts', 0, 'link', 'w1');
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('b1', 'p1', 0);
