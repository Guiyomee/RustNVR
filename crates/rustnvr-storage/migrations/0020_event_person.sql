-- The person recognized in the event by the built-in face recognition
-- ([ai.faces]), when live recognition is on and a known face was seen during
-- the event. NULL: nobody recognized (or recognition off). person_score is the
-- cosine similarity of the match (0..=1).
ALTER TABLE events ADD COLUMN person TEXT;
ALTER TABLE events ADD COLUMN person_score REAL;
