use kadr_storage::repos::SettingsRepository;
use serde::{Deserialize, Serialize};

pub const KEY_BACKUP_SCHEDULE: &str = "maintenance.backup_schedule";
pub const KEY_BACKUP_RETENTION: &str = "maintenance.backup_retention";
pub const KEY_LAST_SCHEDULED_BACKUP_AT: &str = "maintenance.last_scheduled_backup_at";
pub const KEY_LAST_GC_AT: &str = "maintenance.last_gc_at";

pub const DEFAULT_BACKUP_RETENTION: usize = 7;
pub const MIN_BACKUP_RETENTION: usize = 1;
pub const MAX_BACKUP_RETENTION: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackupSchedule {
    #[default]
    Off,
    Daily,
    Weekly,
}

impl BackupSchedule {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }

    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "daily" => Self::Daily,
            "weekly" => Self::Weekly,
            _ => Self::Off,
        }
    }

    pub fn interval_secs(&self) -> Option<i64> {
        match self {
            Self::Off => None,
            Self::Daily => Some(86_400),
            Self::Weekly => Some(7 * 86_400),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceSettings {
    pub backup_schedule: BackupSchedule,
    pub backup_retention: usize,
    pub last_scheduled_backup_at: Option<i64>,
    pub last_gc_at: Option<i64>,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            backup_schedule: BackupSchedule::Off,
            backup_retention: DEFAULT_BACKUP_RETENTION,
            last_scheduled_backup_at: None,
            last_gc_at: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MaintenanceSettingsUpdate {
    pub backup_schedule: Option<BackupSchedule>,
    pub backup_retention: Option<usize>,
}

pub async fn load_maintenance_settings(repo: &SettingsRepository) -> MaintenanceSettings {
    let all = repo.get_all().await.unwrap_or_default();
    let backup_schedule = all
        .get(KEY_BACKUP_SCHEDULE)
        .map(|s| BackupSchedule::from_setting(s))
        .unwrap_or_default();
    let backup_retention = all
        .get(KEY_BACKUP_RETENTION)
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.clamp(MIN_BACKUP_RETENTION, MAX_BACKUP_RETENTION))
        .unwrap_or(DEFAULT_BACKUP_RETENTION);
    let last_scheduled_backup_at = all
        .get(KEY_LAST_SCHEDULED_BACKUP_AT)
        .and_then(|s| s.trim().parse::<i64>().ok());
    let last_gc_at = all
        .get(KEY_LAST_GC_AT)
        .and_then(|s| s.trim().parse::<i64>().ok());

    MaintenanceSettings {
        backup_schedule,
        backup_retention,
        last_scheduled_backup_at,
        last_gc_at,
    }
}

pub async fn update_maintenance_settings(
    repo: &SettingsRepository,
    update: MaintenanceSettingsUpdate,
) -> Result<MaintenanceSettings, String> {
    if let Some(ret) = update.backup_retention {
        if !(MIN_BACKUP_RETENTION..=MAX_BACKUP_RETENTION).contains(&ret) {
            return Err(format!(
                "backup_retention must be between {MIN_BACKUP_RETENTION} and {MAX_BACKUP_RETENTION}"
            ));
        }
    }

    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(sched) = update.backup_schedule {
        pairs.push((KEY_BACKUP_SCHEDULE.to_string(), sched.as_str().to_string()));
    }
    if let Some(ret) = update.backup_retention {
        pairs.push((KEY_BACKUP_RETENTION.to_string(), ret.to_string()));
    }

    if !pairs.is_empty() {
        repo.set_many(&pairs)
            .await
            .map_err(|e| format!("Failed to persist maintenance settings: {e}"))?;
    }

    Ok(load_maintenance_settings(repo).await)
}

pub async fn record_last_scheduled_backup_at(repo: &SettingsRepository, epoch_secs: i64) {
    let _ = repo
        .set(KEY_LAST_SCHEDULED_BACKUP_AT, &epoch_secs.to_string())
        .await;
}

pub async fn record_last_gc_at(repo: &SettingsRepository, epoch_secs: i64) {
    let _ = repo.set(KEY_LAST_GC_AT, &epoch_secs.to_string()).await;
}

/// Pure-Rust Howard Hinnant civil-from-days UTC formatter producing `"YYYYMMDD-HHMMSS"`.
pub fn format_utc_timestamp(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let rem = epoch_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};

    #[test]
    fn test_format_utc_timestamp_known_dates() {
        assert_eq!(format_utc_timestamp(0), "19700101-000000");
        // 2026-12-11T20:15:30Z = 1797020130
        assert_eq!(format_utc_timestamp(1_797_020_130), "20261211-201530");
    }

    #[tokio::test]
    async fn test_maintenance_settings_roundtrip_and_validation() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = SettingsRepository::new(pool);

        let defaults = load_maintenance_settings(&repo).await;
        assert_eq!(defaults.backup_schedule, BackupSchedule::Off);
        assert_eq!(defaults.backup_retention, 7);

        assert!(update_maintenance_settings(
            &repo,
            MaintenanceSettingsUpdate {
                backup_schedule: None,
                backup_retention: Some(0),
            }
        )
        .await
        .is_err());

        let updated = update_maintenance_settings(
            &repo,
            MaintenanceSettingsUpdate {
                backup_schedule: Some(BackupSchedule::Daily),
                backup_retention: Some(14),
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.backup_schedule, BackupSchedule::Daily);
        assert_eq!(updated.backup_retention, 14);
    }
}
