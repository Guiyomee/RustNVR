-- A sentence describing the event, written by the vision language model
-- ([ai.vision]) for the cameras that ask for it. NULL: none.
ALTER TABLE events ADD COLUMN description TEXT;
