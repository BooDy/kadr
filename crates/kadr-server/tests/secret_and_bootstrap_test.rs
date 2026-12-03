use kadr_core::models::{LibraryAccessMode, UserRole};
use kadr_server::auth::bootstrap::maybe_bootstrap_env_admin;
use kadr_server::auth::pin::verify_pin;
use kadr_server::auth::secret::load_or_create_jwt_secret;
use kadr_storage::pool::{create_in_memory_pool, initialize_database};
use kadr_storage::repos::UserRepository;
use tempfile::tempdir;

fn count_tmp_files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".jwt.secret.tmp.")
        })
        .count()
}

#[test]
fn test_load_or_create_jwt_secret_creates_0600_and_repairs_permissive_mode() {
    let dir = tempdir().unwrap();
    let nested_dir = dir.path().join("nested").join("data");
    let secret_path = nested_dir.join("jwt.secret");

    // 1. Missing jwt.secret -> generates 64-char alphanumeric secret, persists to disk, 0600 mode
    let secret = load_or_create_jwt_secret(&secret_path).expect("should create jwt.secret");
    assert_eq!(secret.len(), 64);
    assert!(secret.chars().all(|c| c.is_ascii_alphanumeric()));
    assert!(secret_path.is_file());
    assert_eq!(std::fs::read_to_string(&secret_path).unwrap(), secret);
    assert_eq!(count_tmp_files(&nested_dir), 0);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&secret_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 2. Subsequent call returns exact same secret; loosening to 0o644 tightens back to 0o600
    let second = load_or_create_jwt_secret(&secret_path).expect("should load existing jwt.secret");
    assert_eq!(second, secret);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            std::fs::metadata(&secret_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        let repaired =
            load_or_create_jwt_secret(&secret_path).expect("should repair permissive mode");
        assert_eq!(repaired, secret);
        assert_eq!(
            std::fs::metadata(&secret_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        // Owner-execute bit (0o700) is also tightened back to 0o600
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let repaired_exec =
            load_or_create_jwt_secret(&secret_path).expect("should repair 0o700 mode");
        assert_eq!(repaired_exec, secret);
        assert_eq!(
            std::fs::metadata(&secret_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        // Existing owner-read-only 0o400 jwt.secret (e.g. hardened / mounted secret) is preserved
        // at mode 0o400 without loosening to 0o600 and with its exact secret value intact
        let mounted_secret_path = nested_dir.join("mounted_readonly_jwt.secret");
        let mounted_secret_value = "mounted-k8s-secret-value-preserved-verbatim";
        std::fs::write(&mounted_secret_path, format!("{mounted_secret_value}\n")).unwrap();
        std::fs::set_permissions(&mounted_secret_path, std::fs::Permissions::from_mode(0o400))
            .unwrap();

        let loaded_mounted = load_or_create_jwt_secret(&mounted_secret_path)
            .expect("0o400 jwt.secret must succeed without loosening permissions");
        assert_eq!(loaded_mounted, mounted_secret_value);
        assert_eq!(
            std::fs::metadata(&mounted_secret_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o400
        );

        // Restore 0o600 before TempDir drop so cleanup succeeds across all kernels
        std::fs::set_permissions(&mounted_secret_path, std::fs::Permissions::from_mode(0o600))
            .unwrap();
    }

    // 3. Whitespace-only jwt.secret is replaced atomically with a fresh 64-char 0o600 secret
    std::fs::write(&secret_path, "   \n\t  ").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    let regenerated =
        load_or_create_jwt_secret(&secret_path).expect("should replace whitespace-only secret");
    assert_eq!(regenerated.len(), 64);
    assert!(regenerated.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_ne!(regenerated, secret);
    assert_eq!(std::fs::read_to_string(&secret_path).unwrap(), regenerated);
    assert_eq!(count_tmp_files(&nested_dir), 0);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&secret_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[tokio::test]
async fn test_maybe_bootstrap_env_admin_zero_defaults_and_fail_fast_validation() {
    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();
    let user_repo = UserRepository::new(pool);

    // 1. Empty DB + (None, None) -> Ok(false), count == 0 (zero default admin/1234!)
    let seeded = maybe_bootstrap_env_admin(&user_repo, None, None)
        .await
        .expect("empty env should succeed without seeding");
    assert!(!seeded);
    assert_eq!(user_repo.count().await.unwrap(), 0);

    // Whitespace-only env vars also behave as unset
    let seeded_ws = maybe_bootstrap_env_admin(&user_repo, Some("   "), Some("  \t "))
        .await
        .expect("whitespace env should succeed without seeding");
    assert!(!seeded_ws);
    assert_eq!(user_repo.count().await.unwrap(), 0);

    // 2. Empty DB + (Some("admin"), None) -> Err(...) (KADR_ADMIN_USER without KADR_ADMIN_PIN)
    let err_no_pin = maybe_bootstrap_env_admin(&user_repo, Some("admin"), None)
        .await
        .expect_err("user without PIN must fail fast");
    assert!(
        err_no_pin.contains("KADR_ADMIN_USER is set without KADR_ADMIN_PIN"),
        "unexpected error: {err_no_pin}"
    );
    assert_eq!(user_repo.count().await.unwrap(), 0);

    // 3. Empty DB + (None, Some("12ab")) -> Err(...) (invalid PIN)
    let err_bad_pin = maybe_bootstrap_env_admin(&user_repo, None, Some("12ab"))
        .await
        .expect_err("non-numeric PIN must fail fast");
    assert!(
        err_bad_pin.contains("Invalid KADR_ADMIN_PIN"),
        "unexpected error: {err_bad_pin}"
    );
    assert_eq!(user_repo.count().await.unwrap(), 0);

    // Invalid username with control char also fails fast
    let err_bad_user = maybe_bootstrap_env_admin(&user_repo, Some("bad\nname"), Some("9876"))
        .await
        .expect_err("control-char username must fail fast");
    assert!(
        err_bad_user.contains("Invalid KADR_ADMIN_USER"),
        "unexpected error: {err_bad_user}"
    );
    assert_eq!(user_repo.count().await.unwrap(), 0);

    // 4. Empty DB + (Some("  Captain  "), Some("9876")) -> Ok(true), seeds "Captain"
    let seeded_captain = maybe_bootstrap_env_admin(&user_repo, Some("  Captain  "), Some("9876"))
        .await
        .expect("valid env admin should seed");
    assert!(seeded_captain);
    assert_eq!(user_repo.count().await.unwrap(), 1);

    let captain = user_repo
        .get_by_username("Captain")
        .await
        .unwrap()
        .expect("Captain should exist");
    assert_eq!(captain.role, UserRole::Admin);
    assert_eq!(captain.library_access_mode, LibraryAccessMode::All);
    assert!(captain.allowed_library_ids.is_empty());
    assert_eq!(captain.token_version, 0);
    assert_eq!(captain.avatar_color, None);
    assert!(verify_pin("9876", &captain.pin_hash).unwrap());

    // 5. Non-empty DB (count == 1) + (Some("Other"), Some("not-even-valid")) -> Ok(false)
    let ignored = maybe_bootstrap_env_admin(&user_repo, Some("Other"), Some("not-even-valid"))
        .await
        .expect("env vars must be ignored once setup is completed");
    assert!(!ignored);
    assert_eq!(user_repo.count().await.unwrap(), 1);

    // Default username fallback ("admin") when only KADR_ADMIN_PIN is provided on an empty DB
    let pool_default = create_in_memory_pool().unwrap();
    initialize_database(&pool_default).await.unwrap();
    let repo_default = UserRepository::new(pool_default);

    let seeded_default = maybe_bootstrap_env_admin(&repo_default, None, Some(" 4321 "))
        .await
        .expect("PIN-only env bootstrap should default username to admin");
    assert!(seeded_default);
    let default_admin = repo_default
        .get_by_username("admin")
        .await
        .unwrap()
        .expect("default 'admin' user should exist");
    assert_eq!(default_admin.role, UserRole::Admin);
    assert!(verify_pin("4321", &default_admin.pin_hash).unwrap());
}
