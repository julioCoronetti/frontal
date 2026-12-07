use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

pub(crate) const DEFAULT_READONLY_BUSY_TIMEOUT: Duration = Duration::from_millis(300);

pub(crate) fn open_readonly(path: &Path) -> Option<Connection> {
    open_readonly_with_timeout(path, DEFAULT_READONLY_BUSY_TIMEOUT)
}

pub(crate) fn open_readonly_with_timeout(
    path: &Path,
    busy_timeout: Duration,
) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    conn.busy_timeout(busy_timeout).ok()?;
    Some(conn)
}
