use rand::distributions::Alphanumeric;
use rand::Rng;
use std::io::Write;
use std::path::Path;

pub fn generate_jwt_secret() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(64)
        .map(char::from)
        .collect()
}

pub fn load_or_create_jwt_secret(secret_path: &Path) -> std::io::Result<String> {
    if secret_path.exists() {
        let content = std::fs::read_to_string(secret_path)?;
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let meta = std::fs::metadata(secret_path)?;
                let mode = meta.permissions().mode();
                if (mode & 0o177) != 0 {
                    match std::fs::set_permissions(
                        secret_path,
                        std::fs::Permissions::from_mode(0o600),
                    ) {
                        Ok(()) => {
                            tracing::info!(
                                path = ?secret_path,
                                "Tightened existing jwt.secret file permissions to 0600"
                            );
                        }
                        Err(err) => {
                            tracing::warn!(
                                path = ?secret_path,
                                error = %err,
                                "Could not tighten jwt.secret permissions to 0600 (e.g. read-only mount); continuing with existing secret"
                            );
                        }
                    }
                }
            }
            return Ok(trimmed.to_string());
        }
    }

    let generated = generate_jwt_secret();
    let parent = secret_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    let tmp_path = parent.join(format!(".jwt.secret.tmp.{}", uuid::Uuid::new_v4()));
    let write_result = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(generated.as_bytes())?;
        file.sync_all()?;
        drop(file);

        std::fs::rename(&tmp_path, secret_path)?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    tracing::info!(path = ?secret_path, "Generated and saved new JWT secret");
    Ok(generated)
}
