-- A Report carrying a document representation, so the document check would pass
-- if it ran against 'Report' — against the nonexistent 'Raport' it must not run.
INSERT INTO resources (id, class) VALUES ('r1', 'Report');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('r1', 'document', 'https://iiif.example.org/0123/r1.pdf/file', 0);
