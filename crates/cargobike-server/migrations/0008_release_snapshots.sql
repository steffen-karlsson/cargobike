-- F-105: the release's pinned snapshot, persisted at create (the
-- create core's provision result). The endpoint serves it verbatim;
-- the interpreter's purity rule (the body is a function of the
-- snapshot) is what makes serving the PINNED one the honest answer.
ALTER TABLE releases ADD COLUMN IF NOT EXISTS snapshot JSONB;
