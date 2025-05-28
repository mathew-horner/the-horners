# Wedding Site

The wedding site for Bridget and me.

## Database

The server uses an SQLite database for data storage. This database is
*completely* managed by the server process. If necessary, it is created and
migrated automatically on server start.

## Shared Secret

The server provides some API endpoints for administrative actions. Requests to
these endpoints require a shared secret. The secret is defined server side
through the `SECRET` environment variable. It is provided in requests as a
`Bearer` token in the `Authorization` header: `Authorization: Bearer <secret>`.

## Invite Codes

Each invite has a 4-character alphanumeric code which uniquely identifies it.
The code is randomly generated when the invite is created. Invite codes are
treated case *insensitively* (for example: "ab12" and "AB12" are the same)
