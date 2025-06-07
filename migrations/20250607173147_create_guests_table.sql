CREATE TABLE guests (
    code TEXT,
    full_name TEXT,
    attending INTEGER,
    PRIMARY KEY (code, full_name),
    FOREIGN KEY (code) REFERENCES invites (code) ON DELETE CASCADE
);
