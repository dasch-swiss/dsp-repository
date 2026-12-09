-- k1 (Kapitel) links to f1 (File), whose one representation is a PDF.
INSERT INTO resources (id, class) VALUES ('k1', 'Kapitel'), ('f1', 'File');
INSERT INTO properties (resource_id, name, seq, value_type, value_text)
    VALUES ('k1', 'name', 0, 'text', 'Kapitel 1');
INSERT INTO properties (resource_id, name, seq, value_type, target_id)
    VALUES ('k1', 'file', 0, 'link', 'f1');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('f1', 'document', 'https://iiif.example.org/082B/f1.pdf/file', 0);
