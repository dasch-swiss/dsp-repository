-- Report r1 carries an image representation, and no Report a document one.
INSERT INTO resources (id, class) VALUES ('r1', 'Report');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('r1', 'image', 'https://example.org/full/max/0/default.jpg', 0);
