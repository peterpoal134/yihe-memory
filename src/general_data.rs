//! Never adopt an existing, unrelated directory. Both launchers use the same guard.
use std::{fs, io::Write, path::Path};
const SIGNATURE: &[u8] = b"yihe-general-v1\n";
pub fn prepare(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err("请指定绝对路径作为独立数据目录".into());
    }
    fs::create_dir_all(dir).map_err(|_| "无法创建数据目录")?;
    let info = fs::symlink_metadata(dir).map_err(|_| "无法检查数据目录")?;
    if !info.is_dir() || info.file_type().is_symlink() {
        return Err("不支持链接目录".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return Err("不支持重解析目录".into());
        }
    }
    let mark = dir.join(".yihe-general");
    if let Ok(meta) = fs::symlink_metadata(&mark) {
        if meta.is_file()
            && !meta.file_type().is_symlink()
            && meta.len() == SIGNATURE.len() as u64
            && fs::read(&mark).as_deref().is_ok_and(|v| v == SIGNATURE)
        {
            return Ok(());
        }
        return Err("数据目录标记无效".into());
    }
    if fs::read_dir(dir)
        .map_err(|_| "无法检查目录内容")?
        .next()
        .is_some()
    {
        return Err("数据目录有其他文件，请选择空目录或已有的通用版目录".into());
    }
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&mark)
        .and_then(|mut f| f.write_all(SIGNATURE))
        .map_err(|_| "无法建立数据目录标记".into())
}
// Keep the interlock outside the root so a staged directory can replace it.
// The wizard holds the same handle until publication or rollback completes.
#[cfg(windows)]
pub fn enter(dir: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    if !dir.is_absolute() {
        return Err("请指定绝对数据目录".into());
    }
    let parent = dir.parent().ok_or("数据目录需要独立子目录")?;
    fs::create_dir_all(parent).map_err(|_| "无法建立数据目录的上级目录")?;
    let lock = parent.join(format!(
        ".{}.yihe.lock",
        dir.file_name()
            .and_then(|s| s.to_str())
            .ok_or("无效数据目录")?
    ));
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(false)
        .create(true)
        .share_mode(0)
        .custom_flags(0x00200000)
        .open(lock)
        .map_err(|_| "服务或迁移已在使用数据目录，请先退出")?;
    if f.metadata().map_err(|_| "无法检查迁移状态")?.len() != 0 {
        return Err("发现未完成的迁移，请先运行迁移助手恢复".into());
    }
    Ok(f)
}
#[cfg(test)]
mod tests {
    #[test]
    fn accepts_new_store_and_rejects_unrelated_data() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("general-root-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("original.data"), "keep").unwrap();
        assert!(prepare(&dir).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let sub = dir.join("fresh");
        prepare(&sub).unwrap();
        fs::write(sub.join("test.data"), "test").unwrap();
        prepare(&sub).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
