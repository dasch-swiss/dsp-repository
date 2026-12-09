-- good-document: one Report with a PDF as its document representation.
INSERT INTO resources (id, class) VALUES ('r1', 'Report');
INSERT INTO properties (resource_id, name, seq, value_type, value_text)
    VALUES ('r1', 'name', 0, 'text', 'Jahresbericht 1489');
INSERT INTO representations (resource_id, kind, uri, alt, attribution, seq)
    VALUES ('r1', 'document', 'https://iiif.example.org/0123/annual-1489.pdf/file', 'Jahresbericht 1489',
            'Anna Muster · CC BY 4.0', 0);
