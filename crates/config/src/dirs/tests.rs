use super::*;

#[test]
fn the_home_holds_both_directories() {
    let home = std::env::temp_dir().join("hanafubuki-agent-home");
    assert_eq!(
        AgentDirs::resolve(Some(home.clone())).unwrap(),
        AgentDirs {
            config_dir: home.clone(),
            data_dir: home,
        }
    );
    let relative = AgentDirs::resolve(Some(PathBuf::from("agent-home"))).unwrap();
    assert!(relative.config_dir.is_absolute());
    assert!(relative.config_dir.ends_with("agent-home"));
}

#[test]
fn without_a_home_the_operating_systems_directories_are_used() {
    let dirs = AgentDirs::resolve(None).unwrap();
    assert_eq!(
        dirs.config_dir,
        dirs::config_dir().unwrap().join("hanafubuki-agent")
    );
    assert_eq!(
        dirs.data_dir,
        dirs::data_dir().unwrap().join("hanafubuki-agent")
    );
}

#[test]
fn daemon_identity_includes_both_directories_and_survives_first_start() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = AgentDirs {
        config_dir: tmp.path().join("configuration"),
        data_dir: tmp.path().join("data/sessions"),
    };
    let id = dirs.instance_id().unwrap();
    std::fs::create_dir_all(&dirs.config_dir).unwrap();
    std::fs::create_dir_all(&dirs.data_dir).unwrap();
    assert_eq!(id, dirs.instance_id().unwrap());
    assert_ne!(
        id,
        AgentDirs {
            config_dir: tmp.path().join("other"),
            ..dirs.clone()
        }
        .instance_id()
        .unwrap()
    );
    assert_ne!(
        id,
        AgentDirs {
            data_dir: tmp.path().join("other"),
            ..dirs.clone()
        }
        .instance_id()
        .unwrap()
    );
    #[cfg(unix)]
    {
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&dirs.data_dir, &alias).unwrap();
        assert_eq!(
            id,
            AgentDirs {
                data_dir: alias,
                ..dirs
            }
            .instance_id()
            .unwrap()
        );
    }
}
