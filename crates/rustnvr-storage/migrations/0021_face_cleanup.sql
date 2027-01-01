-- What is left to erase of the people removed from the face recognition.

-- Thumbnail files still to delete: the storage did not answer, or refused.
CREATE TABLE face_thumbnails_to_delete (
    thumbnail TEXT PRIMARY KEY
);

-- Identifiers of the people removed: never given again, and their sensors
-- are cleared from the MQTT broker at each connection (it may have been
-- unreachable, or MQTT off, when they were removed).
CREATE TABLE face_people_gone (
    id INTEGER PRIMARY KEY
);
