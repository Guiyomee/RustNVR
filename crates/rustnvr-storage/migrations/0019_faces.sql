-- Built-in face recognition (issue #47): enrolled people and the face
-- embeddings that identify them. The thumbnails are small JPEG files under
-- <recordings>/.faces/, pointed at by `thumbnail`.

-- One enrolled person: a name and when they were created.
CREATE TABLE face_people (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);

-- One reference face of a person: its 128-float embedding (little-endian
-- f32 blob, 512 bytes), a thumbnail file, and where it came from (so the
-- interface can show the original and the maintainer can judge it).
CREATE TABLE face_embeddings (
    id INTEGER PRIMARY KEY,
    person INTEGER NOT NULL REFERENCES face_people (id) ON DELETE CASCADE,
    embedding BLOB NOT NULL,
    thumbnail TEXT NOT NULL,
    camera TEXT NOT NULL,
    day TEXT NOT NULL,
    file TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    created_ms INTEGER NOT NULL
);

CREATE INDEX face_embeddings_person ON face_embeddings (person);
