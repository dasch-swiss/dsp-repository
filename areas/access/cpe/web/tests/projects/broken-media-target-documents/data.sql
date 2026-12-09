-- r1 (Character) links to d1 (Report), whose one representation is a PDF.
INSERT INTO resources (id, class) VALUES ('r1', 'Character'), ('d1', 'Report');
INSERT INTO properties (resource_id, name, seq, value_type, target_id)
    VALUES ('r1', 'report', 0, 'link', 'd1');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('d1', 'document', 'https://iiif.example.org/0123/d1.pdf/file', 0);
