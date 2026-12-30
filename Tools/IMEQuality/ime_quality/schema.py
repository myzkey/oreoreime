"""The tables. A new version is one more entry in MIGRATIONS; entries never change."""

APPLICATION_ID = 0x494D4551  # "IMEQ": tells our files from any other database.

_V1 = '''
CREATE TABLE manifests(
    hash TEXT PRIMARY KEY, kind TEXT NOT NULL, content TEXT NOT NULL, created TEXT NOT NULL) STRICT;

-- One version of something that data was taken from.
CREATE TABLE sources(
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, sha256 TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('synthetic','repository','licensed')),
    license TEXT NOT NULL, origin TEXT NOT NULL, publishable INTEGER NOT NULL CHECK(publishable IN (0,1)), imported TEXT NOT NULL,
    sequence INTEGER NOT NULL UNIQUE, -- Grows with each import, so going back to an older file counts.
    UNIQUE(name, sha256)) STRICT;

-- What a source says, word for word in `original`. Never a label of ours.
CREATE TABLE source_records(
    source INTEGER NOT NULL REFERENCES sources(id), record TEXT NOT NULL, item INTEGER NOT NULL CHECK(item>=0),
    kind TEXT NOT NULL CHECK(kind IN ('accepted','variant','held','excluded')), category TEXT NOT NULL,
    reading TEXT NOT NULL, surface TEXT NOT NULL, key_reading TEXT NOT NULL, key_surface TEXT NOT NULL,
    match TEXT CHECK(match IN ('exact','contains')), original TEXT NOT NULL,
    CHECK((kind='excluded') = (match IS NOT NULL)), PRIMARY KEY(source, record, item)) STRICT;
CREATE INDEX source_records_key ON source_records(key_reading, key_surface);

CREATE TABLE inputs(
    id TEXT PRIMARY KEY, reading TEXT NOT NULL, category TEXT NOT NULL, family TEXT NOT NULL,
    mode TEXT CHECK(mode IN ('suggestion','conversion','handover')), typed_keys TEXT, seed INTEGER, source INTEGER NOT NULL REFERENCES sources(id),
    -- Typed letters after the reading that are not kana yet, and the input that this is the beginning of.
    unfinished TEXT NOT NULL, prefix_of TEXT REFERENCES inputs(id),
    -- What is held out is only for the last comparison: never for choosing exclusions or for training.
    split TEXT NOT NULL CHECK(split IN ('train','development','holdout')), roots TEXT NOT NULL) STRICT;

-- Every reading that an input can bring up. Converting before the last kana is
-- finished takes the letters along: あさから and あさからs, りな and りなっk (rinakk).
CREATE VIEW input_readings AS
    SELECT id AS input, reading AS key_reading, split, source FROM inputs
    UNION SELECT id, reading||CASE WHEN length(unfinished)>1 AND substr(unfinished,1,1)=substr(unfinished,2,1) THEN 'っ'||substr(unfinished,2) ELSE unfinished END, split, source FROM inputs;

CREATE TABLE runs(
    id TEXT PRIMARY KEY, created TEXT NOT NULL, status TEXT NOT NULL CHECK(status IN ('running','finished','failed','cancelled')),
    seed INTEGER, engine TEXT NOT NULL, model TEXT NOT NULL, dictionary TEXT NOT NULL, profile TEXT NOT NULL, commit_hash TEXT NOT NULL,
    input TEXT NOT NULL, config TEXT NOT NULL, manifest TEXT REFERENCES manifests(hash)) STRICT;

-- One request. No row: not asked yet. 'empty': asked, and there was nothing.
CREATE TABLE retrievals(
    id INTEGER PRIMARY KEY, run TEXT NOT NULL REFERENCES runs(id), input TEXT NOT NULL REFERENCES inputs(id),
    stage TEXT NOT NULL CHECK(stage IN ('decoder','ranked','presented','corrected')), mode TEXT NOT NULL CHECK(mode IN ('diagnostic','suggestion','conversion','handover')),
    retrieval_limit INTEGER NOT NULL CHECK(retrieval_limit BETWEEN 1 AND 1000), status TEXT NOT NULL CHECK(status IN ('ok','empty','error')),
    returned INTEGER NOT NULL CHECK(returned>=0), milliseconds REAL CHECK(milliseconds>=0), error TEXT,
    CHECK((status='ok') = (returned>0)), CHECK((status='error') = (error IS NOT NULL)),
    UNIQUE(run, input, stage, mode, retrieval_limit)) STRICT;

-- Inputs that a run is through with. No row: still to be asked. Written together
-- with everything that was seen, so that a run can go on after any interruption.
CREATE TABLE collected(
    run TEXT NOT NULL REFERENCES runs(id), input TEXT NOT NULL REFERENCES inputs(id), status TEXT NOT NULL CHECK(status IN ('done','failed')),
    attempts INTEGER NOT NULL CHECK(attempts>=1), reading TEXT NOT NULL, unfinished TEXT NOT NULL, error TEXT,
    CHECK(status='failed' OR error IS NULL), PRIMARY KEY(run, input)) STRICT;

CREATE TABLE observations(
    retrieval INTEGER NOT NULL REFERENCES retrievals(id), rank INTEGER NOT NULL CHECK(rank>=1),
    reading TEXT NOT NULL, surface TEXT NOT NULL, key_reading TEXT NOT NULL, key_surface TEXT NOT NULL, origin TEXT NOT NULL,
    PRIMARY KEY(retrieval, rank)) STRICT;
CREATE INDEX observations_key ON observations(key_reading, key_surface);

-- Suggestions by rules or models. They decide nothing.
CREATE TABLE proposals(
    id TEXT PRIMARY KEY, key_reading TEXT NOT NULL, key_surface TEXT NOT NULL,
    label TEXT NOT NULL CHECK(label IN ('valid','valid_variant','invalid','low_quality','context_dependent','unknown')),
    proposer TEXT NOT NULL, proposer_version TEXT NOT NULL,
    reason TEXT NOT NULL, -- One word; what it rests on is in `evidence`, and where the candidate came from in `origins`.
    evidence TEXT NOT NULL CHECK(json_valid(evidence)), origins TEXT NOT NULL, confidence REAL CHECK(confidence BETWEEN 0 AND 1),
    created TEXT NOT NULL) STRICT;
CREATE INDEX proposals_key ON proposals(key_reading, key_surface);

-- Decisions by people. Only ever added to; the newest one counts. 'withdrawn' takes
-- back all before it, 'rejected' is about a proposed label, 'abstained' about none.
CREATE TABLE reviews(
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, key_reading TEXT NOT NULL, key_surface TEXT NOT NULL,
    decision TEXT NOT NULL CHECK(decision IN ('approved','rejected','abstained','withdrawn')),
    label TEXT CHECK(label IN ('valid','valid_variant','invalid','low_quality','context_dependent','unknown')),
    -- How far a negative label reaches; NULL is not decided yet and must not be applied.
    scope TEXT CHECK(scope IN ('everywhere','suggestions','ranking')),
    proposal TEXT REFERENCES proposals(id), reviewer TEXT NOT NULL, reason TEXT NOT NULL, created TEXT NOT NULL,
    CHECK((decision IN ('withdrawn','abstained')) = (label IS NULL)),
    CHECK(scope IS NULL OR decision='approved' AND label IN ('invalid','low_quality'))) STRICT;
CREATE INDEX reviews_key ON reviews(key_reading, key_surface);
CREATE TRIGGER reviews_stay_as_they_are BEFORE UPDATE ON reviews BEGIN SELECT RAISE(ABORT, 'reviews are only added to'); END;
CREATE TRIGGER reviews_are_kept BEFORE DELETE ON reviews BEGIN SELECT RAISE(ABORT, 'reviews are only added to'); END;

-- Older proposals stay; the newest of each proposer counts.
CREATE VIEW current_proposals AS
    SELECT * FROM proposals AS newest WHERE rowid=(SELECT max(rowid) FROM proposals WHERE key_reading=newest.key_reading AND key_surface=newest.key_surface AND proposer=newest.proposer);
CREATE VIEW approved_labels AS
    SELECT key_reading, key_surface, label, scope, id, proposal, reviewer, reason, created FROM reviews AS newest
    WHERE decision='approved' AND sequence=(SELECT max(sequence) FROM reviews WHERE key_reading=newest.key_reading AND key_surface=newest.key_surface AND decision IN ('approved','withdrawn'));
-- Sources as they were last imported.
CREATE VIEW current_records AS
    SELECT source_records.*, sources.name FROM source_records JOIN sources ON sources.id=source
    WHERE sources.sequence=(SELECT max(sequence) FROM sources AS other WHERE other.name=sources.name);
'''

MIGRATIONS: list[str] = [_V1]
