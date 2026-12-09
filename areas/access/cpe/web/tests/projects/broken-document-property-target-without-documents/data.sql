-- k1 (Kapitel) links to f1 (File), which carries an image representation and no document.
INSERT INTO resources (id, class) VALUES ('k1', 'Kapitel'), ('f1', 'File');
INSERT INTO properties (resource_id, name, seq, value_type, target_id)
    VALUES ('k1', 'file', 0, 'link', 'f1');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('f1', 'image', 'https://example.org/full/max/0/default.jpg', 0);
