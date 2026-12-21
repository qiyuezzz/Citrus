//! 持久数据与可清理的封面、乐库缓存分开存放。
use serde::Serialize;
use std::{
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

pub fn data_file(name: &str) -> PathBuf {
    gtk::glib::user_data_dir().join("citrus").join(name)
}

pub fn save(path: &Path, value: &impl Serialize) -> io::Result<()> {
    save_with(path, |writer| {
        serde_json::to_writer(writer, value).map_err(Into::into)
    })
}

pub fn save_pretty(path: &Path, value: &impl Serialize) -> io::Result<()> {
    save_with(path, |writer| {
        serde_json::to_writer_pretty(writer, value).map_err(Into::into)
    })
}

fn save_with(
    path: &Path,
    write_fn: impl FnOnce(&mut BufWriter<fs::File>) -> io::Result<()>,
) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".save-{:016x}.tmp", rand::random::<u64>()));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut writer = BufWriter::new(options.open(&temp)?);
    let result = (|| -> io::Result<()> {
        write_fn(&mut writer)?;
        writer.flush()?;
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
