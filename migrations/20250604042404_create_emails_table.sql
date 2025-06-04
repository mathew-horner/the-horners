CREATE TABLE emails (
    code TEXT,
    email TEXT,
    PRIMARY KEY (code, email),
    FOREIGN KEY (code) REFERENCES invites (code) ON DELETE CASCADE
);
