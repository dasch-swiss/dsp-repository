-- broken-document-beside-reader: the Book carries a PDF, so the document
-- check passes. It has no compound_parts rows, so the compound-viewer's own
-- media check is skipped (as in broken-pages-beside-record-viewer).
INSERT INTO resources (id, class) VALUES ('b1', 'Book');
INSERT INTO representations (resource_id, kind, uri, seq)
    VALUES ('b1', 'document', 'https://iiif.example.org/0123/b1.pdf/file', 0);
