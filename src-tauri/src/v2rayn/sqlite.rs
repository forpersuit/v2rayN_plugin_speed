use crate::model::NodeInfo;
use chrono::{Datelike, Local, NaiveDate};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
#[cfg(test)]
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
#[cfg(test)]
const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
const SQLITE_OPEN_NOMUTEX: c_int = 0x0000_8000;
const SQLITE_NULL: c_int = 5;

/// .NET `DateTime.Ticks` for 1970-01-01 00:00:00 (100ns units since 0001-01-01).
const DOTNET_UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
const TICKS_PER_DAY: i64 = 864_000_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbTrafficBaseline {
    /// Stored in bytes (converted from v2rayN's KB storage).
    pub today_up_bytes: u64,
    pub today_down_bytes: u64,
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub date_ticks: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbNodeSnapshot {
    pub node: Option<NodeInfo>,
    pub baseline: DbTrafficBaseline,
}

type SqliteInitialize = unsafe extern "system" fn() -> c_int;
type SqliteOpenV2 = unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type SqliteBusyTimeout = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
type SqlitePrepareV2 = unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type SqliteBindText = unsafe extern "system" fn(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
type SqliteStep = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteColumnType = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;
type SqliteColumnText = unsafe extern "system" fn(*mut c_void, c_int) -> *const u8;
type SqliteColumnInt64 = unsafe extern "system" fn(*mut c_void, c_int) -> i64;
type SqliteFinalize = unsafe extern "system" fn(*mut c_void) -> c_int;
type SqliteCloseV2 = unsafe extern "system" fn(*mut c_void) -> c_int;

struct SqliteApi {
    _lib: Library,
    open_v2: SqliteOpenV2,
    busy_timeout: SqliteBusyTimeout,
    prepare_v2: SqlitePrepareV2,
    bind_text: SqliteBindText,
    step: SqliteStep,
    column_type: SqliteColumnType,
    column_text: SqliteColumnText,
    column_int64: SqliteColumnInt64,
    finalize: SqliteFinalize,
    close_v2: SqliteCloseV2,
}

unsafe impl Send for SqliteApi {}
unsafe impl Sync for SqliteApi {}

static SQLITE_API: OnceLock<Result<SqliteApi, String>> = OnceLock::new();

fn sqlite_library_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        // Prefer Windows' built-in System32 winsqlite3.dll over any third-party sqlite3.dll
        // that may exist earlier on PATH (e.g., MSYS2/Strawberry Perl/Python toolchains).
        &["winsqlite3.dll", "sqlite3.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["/usr/lib/libsqlite3.dylib", "libsqlite3.dylib"]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        &["libsqlite3.so.0", "libsqlite3.so"]
    }
}

unsafe fn resolve_sqlite_api(lib: Library) -> Result<SqliteApi, String> {
    if let Ok(init_sym) = lib.get::<SqliteInitialize>(b"sqlite3_initialize\0") {
        let rc = (*init_sym)();
        if rc != SQLITE_OK {
            return Err(format!("sqlite3_initialize failed with rc={rc}"));
        }
    }

    let open_v2: SqliteOpenV2 = *lib
        .get(b"sqlite3_open_v2\0")
        .map_err(|e| format!("Failed to load sqlite3_open_v2: {e}"))?;
    let busy_timeout: SqliteBusyTimeout = *lib
        .get(b"sqlite3_busy_timeout\0")
        .map_err(|e| format!("Failed to load sqlite3_busy_timeout: {e}"))?;
    let prepare_v2: SqlitePrepareV2 = *lib
        .get(b"sqlite3_prepare_v2\0")
        .map_err(|e| format!("Failed to load sqlite3_prepare_v2: {e}"))?;
    let bind_text: SqliteBindText = *lib
        .get(b"sqlite3_bind_text\0")
        .map_err(|e| format!("Failed to load sqlite3_bind_text: {e}"))?;
    let step: SqliteStep = *lib
        .get(b"sqlite3_step\0")
        .map_err(|e| format!("Failed to load sqlite3_step: {e}"))?;
    let column_type: SqliteColumnType = *lib
        .get(b"sqlite3_column_type\0")
        .map_err(|e| format!("Failed to load sqlite3_column_type: {e}"))?;
    let column_text: SqliteColumnText = *lib
        .get(b"sqlite3_column_text\0")
        .map_err(|e| format!("Failed to load sqlite3_column_text: {e}"))?;
    let column_int64: SqliteColumnInt64 = *lib
        .get(b"sqlite3_column_int64\0")
        .map_err(|e| format!("Failed to load sqlite3_column_int64: {e}"))?;
    let finalize: SqliteFinalize = *lib
        .get(b"sqlite3_finalize\0")
        .map_err(|e| format!("Failed to load sqlite3_finalize: {e}"))?;
    let close_v2: SqliteCloseV2 = match lib.get(b"sqlite3_close_v2\0") {
        Ok(sym) => *sym,
        Err(_) => *lib
            .get(b"sqlite3_close\0")
            .map_err(|e| format!("Failed to load sqlite3_close: {e}"))?,
    };
    Ok(SqliteApi {
        _lib: lib,
        open_v2,
        busy_timeout,
        prepare_v2,
        bind_text,
        step,
        column_type,
        column_text,
        column_int64,
        finalize,
        close_v2,
    })
}

fn load_sqlite_api() -> Result<&'static SqliteApi, String> {
    let result = SQLITE_API.get_or_init(|| unsafe {
        let mut last_err = String::new();
        for name in sqlite_library_candidates() {
            match Library::new(name) {
                Ok(lib) => match resolve_sqlite_api(lib) {
                    Ok(api) => return Ok(api),
                    Err(e) => {
                        last_err = format!("{name}: {e}");
                    }
                },
                Err(e) => {
                    last_err = format!("{name}: {e}");
                }
            }
        }
        Err(format!("Failed to load system SQLite library ({last_err})"))
    });

    result.as_ref().map_err(|e| e.clone())
}

/// Convert a local calendar date to .NET `DateTime.Date.Ticks`.
pub fn dotnet_date_ticks(date: NaiveDate) -> i64 {
    let unix_epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid epoch");
    let days = (date - unix_epoch).num_days();
    DOTNET_UNIX_EPOCH_TICKS + days * TICKS_PER_DAY
}

pub fn today_dotnet_ticks() -> i64 {
    let now = Local::now();
    let date = NaiveDate::from_ymd_opt(now.year(), now.month(), now.day()).expect("valid local date");
    dotnet_date_ticks(date)
}

/// Matches ServiceLib/Enums/EConfigType.cs.
pub fn config_type_name(code: i64) -> &'static str {
    match code {
        1 => "VMess",
        2 => "Custom",
        3 => "Shadowsocks",
        4 => "SOCKS",
        5 => "VLESS",
        6 => "Trojan",
        7 => "Hysteria2",
        8 => "TUIC",
        9 => "WireGuard",
        10 => "HTTP",
        11 => "Anytls",
        12 => "Naive",
        13 => "Outbound",
        14 => "MASQUE",
        101 => "PolicyGroup",
        102 => "ProxyChain",
        _ => "Unknown",
    }
}

/// Matches ServiceLib/Enums/ECoreType.cs common values.
pub fn core_type_name(code: Option<i64>) -> String {
    match code {
        Some(1) => "v2fly".to_string(),
        Some(2) => "Xray".to_string(),
        Some(11) => "v2fly_v5".to_string(),
        Some(24) => "sing-box".to_string(),
        Some(25) => "mihomo".to_string(),
        Some(other) => format!("Core({other})"),
        None => String::new(),
    }
}

unsafe fn read_col_string(api: &SqliteApi, stmt: *mut c_void, col: c_int) -> String {
    if (api.column_type)(stmt, col) == SQLITE_NULL {
        return String::new();
    }
    let ptr = (api.column_text)(stmt, col);
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr as *const c_char)
        .to_string_lossy()
        .into_owned()
}

unsafe fn read_col_opt_i64(api: &SqliteApi, stmt: *mut c_void, col: c_int) -> Option<i64> {
    if (api.column_type)(stmt, col) == SQLITE_NULL {
        None
    } else {
        Some((api.column_int64)(stmt, col))
    }
}

/// Query node metadata and historical traffic baseline from `guiConfigs/guiNDB.db` in read-only mode.
pub fn query_node_and_baseline(
    data_dir: &Path,
    index_id: &str,
    today_ticks: i64,
) -> Result<DbNodeSnapshot, String> {
    let db_path = data_dir.join("guiConfigs").join("guiNDB.db");
    if !db_path.is_file() {
        return Err(format!("Database file not found: {}", db_path.display()));
    }
    query_db_file(&db_path, index_id, today_ticks)
}

pub fn query_db_file(
    db_path: &Path,
    index_id: &str,
    today_ticks: i64,
) -> Result<DbNodeSnapshot, String> {
    let api = load_sqlite_api()?;
    let path_str = db_path
        .to_str()
        .ok_or_else(|| "Database path contains invalid UTF-8".to_string())?;
    let c_path = CString::new(path_str).map_err(|e| format!("Invalid database path: {e}"))?;
    let c_index = CString::new(index_id).map_err(|e| format!("Invalid IndexId: {e}"))?;

    let mut db: *mut c_void = ptr::null_mut();
    let rc = unsafe {
        (api.open_v2)(
            c_path.as_ptr(),
            &mut db,
            SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX,
            ptr::null(),
        )
    };
    if rc != SQLITE_OK || db.is_null() {
        if !db.is_null() {
            unsafe { (api.close_v2)(db) };
        }
        return Err(format!("Failed to open guiNDB.db read-only (rc={rc})"));
    }

    struct DbGuard<'a> {
        api: &'a SqliteApi,
        db: *mut c_void,
    }
    impl Drop for DbGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                (self.api.close_v2)(self.db);
            }
        }
    }
    let _guard = DbGuard { api, db };
    unsafe {
        (api.busy_timeout)(db, 1500);
    }

    let mut snapshot = DbNodeSnapshot::default();

    // 1. Query ProfileItem
    let profile_sql = CString::new(
        "SELECT IndexId, ConfigType, CoreType, Remarks, Address, Port FROM ProfileItem WHERE IndexId = ?1 LIMIT 1",
    )
    .unwrap();
    let mut stmt: *mut c_void = ptr::null_mut();
    let prep_rc = unsafe { (api.prepare_v2)(db, profile_sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
    if prep_rc == SQLITE_OK && !stmt.is_null() {
        unsafe {
            // SQLITE_TRANSIENT = -1
            (api.bind_text)(stmt, 1, c_index.as_ptr(), -1, -1);
            if (api.step)(stmt) == SQLITE_ROW {
                let id = read_col_string(api, stmt, 0);
                let cfg_type = (api.column_int64)(stmt, 1);
                let core_type = read_col_opt_i64(api, stmt, 2);
                let remarks = read_col_string(api, stmt, 3);
                let address = read_col_string(api, stmt, 4);
                let port = (api.column_int64)(stmt, 5);

                snapshot.node = Some(NodeInfo {
                    index_id: id,
                    remarks: if remarks.trim().is_empty() {
                        format!("{address}:{port}")
                    } else {
                        remarks
                    },
                    protocol: config_type_name(cfg_type).to_string(),
                    address,
                    port,
                    core_type: core_type_name(core_type),
                });
            }
            (api.finalize)(stmt);
        }
    }

    // 2. Query ServerStatItem (values stored in KB by v2rayN StatisticsManager)
    let stat_sql = CString::new(
        "SELECT TotalUp, TotalDown, TodayUp, TodayDown, DateNow FROM ServerStatItem WHERE IndexId = ?1 LIMIT 1",
    )
    .unwrap();
    let mut stat_stmt: *mut c_void = ptr::null_mut();
    let stat_prep = unsafe { (api.prepare_v2)(db, stat_sql.as_ptr(), -1, &mut stat_stmt, ptr::null_mut()) };
    if stat_prep == SQLITE_OK && !stat_stmt.is_null() {
        unsafe {
            (api.bind_text)(stat_stmt, 1, c_index.as_ptr(), -1, -1);
            if (api.step)(stat_stmt) == SQLITE_ROW {
                let total_up_kb = (api.column_int64)(stat_stmt, 0).max(0) as u64;
                let total_down_kb = (api.column_int64)(stat_stmt, 1).max(0) as u64;
                let today_up_kb = (api.column_int64)(stat_stmt, 2).max(0) as u64;
                let today_down_kb = (api.column_int64)(stat_stmt, 3).max(0) as u64;
                let date_now = (api.column_int64)(stat_stmt, 4);

                let is_same_day = date_now == today_ticks;
                snapshot.baseline = DbTrafficBaseline {
                    today_up_bytes: if is_same_day { today_up_kb.saturating_mul(1024) } else { 0 },
                    today_down_bytes: if is_same_day { today_down_kb.saturating_mul(1024) } else { 0 },
                    total_up_bytes: total_up_kb.saturating_mul(1024),
                    total_down_bytes: total_down_kb.saturating_mul(1024),
                    date_ticks: date_now,
                };
            }
            (api.finalize)(stat_stmt);
        }
    }

    Ok(snapshot)
}

#[cfg(test)]
pub fn seed_test_db(db_path: &Path, sql: &str) {
    type SqliteExec = unsafe extern "system" fn(
        *mut c_void,
        *const c_char,
        *const c_void,
        *mut c_void,
        *mut *mut c_char,
    ) -> c_int;
    type SqliteFree = unsafe extern "system" fn(*mut c_void);

    let api = load_sqlite_api().expect("system SQLite library available");
    let c_path = CString::new(db_path.to_str().expect("utf8 db path")).unwrap();
    let c_sql = CString::new(sql).unwrap();

    unsafe {
        let exec: SqliteExec = *api._lib.get(b"sqlite3_exec\0").expect("sqlite3_exec");
        let free: SqliteFree = *api._lib.get(b"sqlite3_free\0").expect("sqlite3_free");

        let mut db: *mut c_void = ptr::null_mut();
        let rc = (api.open_v2)(
            c_path.as_ptr(),
            &mut db,
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_NOMUTEX,
            ptr::null(),
        );
        assert_eq!(rc, SQLITE_OK, "sqlite3_open_v2 failed with rc={rc}");
        assert!(!db.is_null());

        let mut err_ptr: *mut c_char = ptr::null_mut();
        let exec_rc = exec(db, c_sql.as_ptr(), ptr::null(), ptr::null_mut(), &mut err_ptr);
        if exec_rc != SQLITE_OK {
            let msg = if !err_ptr.is_null() {
                let s = CStr::from_ptr(err_ptr).to_string_lossy().into_owned();
                free(err_ptr as *mut c_void);
                s
            } else {
                format!("rc={exec_rc}")
            };
            (api.close_v2)(db);
            panic!("sqlite3_exec failed: {msg}");
        }
        (api.close_v2)(db);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn dotnet_ticks_match_known_date() {
        // 2026-12-28 00:00:00 should be exact multiple of TICKS_PER_DAY from 1970-01-01
        let d = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let ticks = dotnet_date_ticks(d);
        let d_next = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        assert_eq!(dotnet_date_ticks(d_next) - ticks, TICKS_PER_DAY);
        assert_eq!(
            dotnet_date_ticks(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()),
            DOTNET_UNIX_EPOCH_TICKS
        );
    }

    #[test]
    fn reads_profile_and_resets_stale_today_traffic_from_real_sqlite_db() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("guiNDB.db");
        let today = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let yesterday = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        let today_ticks = dotnet_date_ticks(today);
        let yesterday_ticks = dotnet_date_ticks(yesterday);

        let sql = format!(
            "CREATE TABLE ProfileItem (IndexId TEXT PRIMARY KEY, ConfigType INTEGER, CoreType INTEGER, Remarks TEXT, Address TEXT, Port INTEGER);
             CREATE TABLE ServerStatItem (IndexId TEXT PRIMARY KEY, TotalUp INTEGER, TotalDown INTEGER, TodayUp INTEGER, TodayDown INTEGER, DateNow INTEGER);
             INSERT INTO ProfileItem VALUES ('n1', 5, 2, 'HK-01 IEPL', 'hk.example.com', 443);
             INSERT INTO ServerStatItem VALUES ('n1', 100, 500, 10, 50, {today_ticks});
             INSERT INTO ProfileItem VALUES ('n2', 7, 24, 'JP-Hy2', 'jp.example.com', 8443);
             INSERT INTO ServerStatItem VALUES ('n2', 200, 800, 30, 90, {yesterday_ticks});"
        );

        seed_test_db(&db_path, &sql);

        // Same day: TodayUp/TodayDown preserved and scaled from KB to Bytes
        let snap1 = query_db_file(&db_path, "n1", today_ticks).unwrap();
        let node1 = snap1.node.expect("node n1 found");
        assert_eq!(node1.remarks, "HK-01 IEPL");
        assert_eq!(node1.protocol, "VLESS");
        assert_eq!(node1.core_type, "Xray");
        assert_eq!(snap1.baseline.today_up_bytes, 10 * 1024);
        assert_eq!(snap1.baseline.today_down_bytes, 50 * 1024);
        assert_eq!(snap1.baseline.total_up_bytes, 100 * 1024);
        assert_eq!(snap1.baseline.total_down_bytes, 500 * 1024);

        // Previous day: TodayUp/TodayDown reset to 0, Total preserved
        let snap2 = query_db_file(&db_path, "n2", today_ticks).unwrap();
        let node2 = snap2.node.expect("node n2 found");
        assert_eq!(node2.protocol, "Hysteria2");
        assert_eq!(node2.core_type, "sing-box");
        assert_eq!(snap2.baseline.today_up_bytes, 0);
        assert_eq!(snap2.baseline.today_down_bytes, 0);
        assert_eq!(snap2.baseline.total_up_bytes, 200 * 1024);
        assert_eq!(snap2.baseline.total_down_bytes, 800 * 1024);
    }
}
