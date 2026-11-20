use super::region::VideoCrop;
use crate::I18N;
use crate::config::{CaptureImageFormat, CaptureVideoConfig};
use gtk::{gdk, gio, glib, prelude::*};
use i18n_embed_fl::fl;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Photo {
        source: &'static str,
        delay: u32,
        crop: bool,
        format: CaptureImageFormat,
    },
    Video {
        source: &'static str,
        region: bool,
        settings: CaptureVideoConfig,
    },
}

pub(super) struct CaptureControl {
    pub(super) stop: gio::Cancellable,
    pub(super) pause: Cell<bool>,
    process: RefCell<Option<gio::Subprocess>>,
    ready: Cell<bool>,
    started_at: Cell<Option<std::time::Instant>>,
    paused_at: Cell<Option<std::time::Instant>>,
    paused_total: Cell<Duration>,
}

impl Default for CaptureControl {
    fn default() -> Self {
        Self {
            stop: gio::Cancellable::new(),
            pause: Cell::new(false),
            process: RefCell::new(None),
            ready: Cell::new(false),
            started_at: Cell::new(None),
            paused_at: Cell::new(None),
            paused_total: Cell::new(Duration::ZERO),
        }
    }
}

impl CaptureControl {
    pub(super) fn toggle_pause(&self) {
        if self.stop.is_cancelled() {
            return;
        }
        let pause = !self.pause.get();
        self.pause.set(pause);
        if pause {
            self.paused_at.set(Some(std::time::Instant::now()));
        } else if let Some(paused_at) = self.paused_at.take() {
            self.paused_total
                .set(self.paused_total.get() + paused_at.elapsed());
        }
        if self.ready.get() {
            if let Some(process) = self.process.borrow().as_ref() {
                process.send_signal(SIGUSR2);
            }
        }
    }

    pub(super) fn elapsed(&self) -> Option<Duration> {
        let started_at = self.started_at.get()?;
        let paused_now = self
            .paused_at
            .get()
            .map_or(Duration::ZERO, |at| at.elapsed());
        Some(started_at.elapsed() - self.paused_total.get() - paused_now)
    }
}

pub(super) struct Capture {
    pub(super) path: PathBuf,
    pub(super) preview: Option<gdk::Texture>,
    pub(super) destination: PathBuf,
    pub(super) warning: Option<String>,
}

fn capture_folder(video: bool) -> PathBuf {
    let (kind, fallback) = if video {
        (glib::UserDirectory::Videos, "Videos")
    } else {
        (glib::UserDirectory::Pictures, "Pictures")
    };
    glib::user_special_dir(kind)
        .filter(|dir| *dir != glib::home_dir())
        .unwrap_or_else(|| glib::home_dir().join(fallback))
        .join("Adrenalina")
}

pub(super) fn remembered_token_path(source: &str) -> PathBuf {
    glib::user_cache_dir()
        .join("captura")
        .join(format!("portal-{source}.token"))
}

const RECORDER_PORTAL_CANCELLED: i32 = 60;
const SIGINT: i32 = 2;
const SIGUSR2: i32 = 12;
const RECORDER_STOP_TIMEOUT: Duration = Duration::from_secs(15);
const RECORDER_READY_MARKER: &[u8] = b"ADRENALINA_RECORDER_READY";

fn recorder_args(
    mode: Mode,
    cursor: bool,
    token_path: Option<&Path>,
    restore: bool,
    output: &Path,
) -> Vec<OsString> {
    let mut args = [
        "-w",
        "portal",
        "-cursor",
        if cursor { "yes" } else { "no" },
        "-restore-portal-session",
        if restore { "yes" } else { "no" },
    ]
    .map(OsString::from)
    .to_vec();
    if let Some(token_path) = token_path {
        args.extend([
            OsString::from("-portal-session-token-filepath"),
            token_path.into(),
        ]);
    }
    if let Mode::Video { settings, .. } = mode {
        args.extend(
            [
                "-f",
                settings.fps.recorder_value(),
                "-k",
                settings.codec.recorder_value(),
                "-s",
                settings.resolution.recorder_value(),
                "-q",
                settings.quality.recorder_value(),
                "-ac",
                "aac",
                "-fallback-cpu-encoding",
                "yes",
            ]
            .map(OsString::from),
        );
        if settings.sound {
            args.extend(["-a", "default_output"].map(OsString::from));
        }
        if settings.microphone {
            args.extend(["-a", "default_input"].map(OsString::from));
        }
    }
    args.extend([OsString::from("-o"), output.into()]);
    args
}

pub(super) async fn capture_file(
    mode: Mode,
    cursor: bool,
    control: Rc<CaptureControl>,
    token_path: Option<&Path>,
    recording_crop: Option<VideoCrop>,
) -> anyhow::Result<Option<Capture>> {
    let video = matches!(mode, Mode::Video { .. });
    let crop = matches!(mode, Mode::Photo { crop: true, .. });
    let folder = capture_folder(video);
    let cache = glib::user_cache_dir().join("captura");
    let (folder_to_create, cache_to_create) = (folder.clone(), cache.clone());
    gio::spawn_blocking(move || {
        fs::create_dir_all(folder_to_create)?;
        fs::create_dir_all(cache_to_create)?;
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("capture directory worker failed"))??;
    let id = glib::uuid_string_random();
    let timestamp = glib::DateTime::now_local()?.format("%Y-%m-%d_%H-%M-%S")?;
    let destination_extension = match mode {
        Mode::Video { .. } => "mp4",
        Mode::Photo {
            format: CaptureImageFormat::Jpeg,
            ..
        } => "jpg",
        Mode::Photo {
            format: CaptureImageFormat::Webp,
            ..
        } => "webp",
        Mode::Photo { .. } => "png",
    };
    let destination = folder.join(format!(
        "Adrenalina-{timestamp}-{}.{destination_extension}",
        &id[..8]
    ));
    let path = if video {
        destination.with_extension("mkv")
    } else if crop || matches!(mode, Mode::Photo { format: CaptureImageFormat::Webp, .. }) {
        cache.join(format!("{id}.png"))
    } else {
        destination.clone()
    };
    let diagnostics = cache.join(format!("{id}.log"));

    let result = async {
        let executable = if Path::new("/.flatpak-info").exists() {
            "/app/bin/gpu-screen-recorder"
        } else {
            "gpu-screen-recorder"
        };
        let args = recorder_args(mode, cursor, token_path, token_path.is_some(), &path);
        let mut argv = Vec::with_capacity(args.len() + 1);
        argv.push(OsString::from(executable));
        argv.extend(args);
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE);
        launcher.set_stderr_file_path(Some(&diagnostics));
        launcher.unsetenv("ADRENALINA_PORTAL_CROP");
        launcher.setenv("ADRENALINA_STOP_ON_SOURCE_LOSS", "1", true);
        if video {
            launcher.setenv("ADRENALINA_REPORT_READY", "1", true);
        }
        if let Some(crop) = recording_crop {
            launcher.setenv("ADRENALINA_PORTAL_CROP", crop.argument(), true);
        }
        match mode {
            Mode::Photo { source, delay, .. } => {
                launcher.setenv("ADRENALINA_CAPTURE_SOURCE", source, true);
                launcher.setenv("ADRENALINA_SCREENSHOT_DELAY", delay.to_string(), true);
            }
            Mode::Video { source, .. } => {
                launcher.unsetenv("ADRENALINA_SCREENSHOT_DELAY");
                launcher.setenv("ADRENALINA_CAPTURE_SOURCE", source, true);
            }
        }
        let child = launcher.spawn(&argv.iter().map(OsString::as_os_str).collect::<Vec<_>>())?;
        *control.process.borrow_mut() = Some(child.clone());
        if let Some(stdout) = child.stdout_pipe() {
            let stream = gio::DataInputStream::new(&stdout);
            let control = control.clone();
            let child = child.clone();
            glib::MainContext::default().spawn_local(async move {
                while let Ok(Some(line)) = stream.read_line_future(glib::Priority::DEFAULT).await {
                    if line.as_ref() == RECORDER_READY_MARKER {
                        *control.process.borrow_mut() = Some(child.clone());
                        control.ready.set(true);
                        control.started_at.set(Some(std::time::Instant::now()));
                        if control.pause.get() {
                            child.send_signal(SIGUSR2);
                        }
                        break;
                    }
                }
            });
        }

        let (cancel_tx, cancel_rx) = futures::channel::oneshot::channel();
        let cancel_tx = Rc::new(RefCell::new(Some(cancel_tx)));
        let cancel_handler = control.stop.connect_local("cancelled", false, move |_| {
            if let Some(sender) = cancel_tx.borrow_mut().take() {
                let _ = sender.send(());
            }
            None
        });
        let wait = child.wait_future();
        futures::pin_mut!(wait);
        if control.stop.is_cancelled() {
            child.send_signal(SIGINT);
            wait_for_recorder(&child).await;
        } else {
            futures::pin_mut!(cancel_rx);
            match futures::future::select(wait, cancel_rx).await {
                futures::future::Either::Left((result, _)) => result?,
                futures::future::Either::Right((_, _)) => {
                    child.send_signal(SIGINT);
                    wait_for_recorder(&child).await;
                }
            }
        }
        control.stop.disconnect(cancel_handler);
        control.ready.set(false);
        control.process.borrow_mut().take();
        let status = child_success(&child);
        let has_output = fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0);
        if status && has_output {
            if video {
                if let Err(error) = remux_to_mp4(&path, &destination, &diagnostics).await {
                    let _ = fs::remove_file(destination.with_extension("mp4.partial"));
                    let warning = fl!(
                        I18N,
                        "capture-remux-error",
                        path = path.display().to_string(),
                        error = error.to_string()
                    );
                    return Ok(Some(Capture {
                        destination: path.clone(),
                        path: path.clone(),
                        preview: None,
                        warning: Some(warning),
                    }));
                }
                if let Err(error) = fs::remove_file(&path) {
                    tracing::warn!(%error, ?path, "could not remove MKV after saving MP4");
                }
                return Ok(Some(Capture {
                    path: destination.clone(),
                    preview: None,
                    destination,
                    warning: None,
                }));
            }
            let webp = matches!(mode, Mode::Photo { format: CaptureImageFormat::Webp, .. });
            if webp {
                let source = path.clone();
                let output = destination.clone();
                gio::spawn_blocking(move || {
                    let pixbuf = gdk_pixbuf::Pixbuf::from_file(source)?;
                    pixbuf.savev(&output, "webp", &[("quality", "90")])
                })
                .await
                .map_err(|_| anyhow::anyhow!("image conversion worker failed"))??;
                fs::remove_file(&path)?;
                return Ok(Some(Capture {
                    path: destination.clone(),
                    preview: None,
                    destination,
                    warning: None,
                }));
            }
            let preview = if crop {
                Some(texture_from_file(path.clone()).await?)
            } else {
                None
            };
            return Ok(Some(Capture {
                path: path.clone(),
                preview,
                destination,
                warning: None,
            }));
        }
        if !has_output
            && (control.stop.is_cancelled() || child.exit_status() == RECORDER_PORTAL_CANCELLED)
        {
            return Ok(None);
        }
        let mut details = Vec::new();
        if let Ok(file) = File::open(&diagnostics) {
            let _ = file.take(8192).read_to_end(&mut details);
        }
        let details = String::from_utf8_lossy(&details);
        tracing::warn!(%details, "GPU Screen Recorder failed");
        let reason = details
            .lines()
            .rev()
            .find(|line| line.contains("error"))
            .unwrap_or_default();
        if has_output && video {
            anyhow::bail!(fl!(
                I18N,
                "capture-video-interrupted",
                path = path.display().to_string(),
                reason = reason
            ));
        }
        anyhow::bail!(fl!(I18N, "capture-recorder-error", reason = reason));
    }
    .await;

    let _ = fs::remove_file(diagnostics);
    if result.as_ref().map_or(true, Option::is_none)
        && (crop || !video || fs::metadata(&path).is_ok_and(|file| file.len() == 0))
    {
        let _ = fs::remove_file(path);
    }
    result
}

async fn texture_from_file(path: PathBuf) -> anyhow::Result<gdk::Texture> {
    let decoded = gio::spawn_blocking(move || {
        let pixbuf = gdk_pixbuf::Pixbuf::from_file(path)?;
        Ok::<_, glib::Error>((
            pixbuf.width(),
            pixbuf.height(),
            pixbuf.rowstride() as usize,
            pixbuf.has_alpha(),
            pixbuf.read_pixel_bytes().as_ref().to_vec(),
        ))
    })
    .await
    .map_err(|_| anyhow::anyhow!("capture preview worker failed"))??;
    let (width, height, stride, has_alpha, pixels) = decoded;
    Ok(gdk::MemoryTexture::new(
        width,
        height,
        if has_alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        },
        &glib::Bytes::from_owned(pixels),
        stride,
    )
    .upcast())
}

async fn wait_for_recorder(child: &gio::Subprocess) {
    let wait = child.wait_future();
    let (timeout_tx, timeout_rx) = futures::channel::oneshot::channel();
    glib::timeout_add_local_once(RECORDER_STOP_TIMEOUT, move || {
        let _ = timeout_tx.send(());
    });
    futures::pin_mut!(wait);
    let timeout = timeout_rx;
    futures::pin_mut!(timeout);
    if matches!(
        futures::future::select(wait, timeout).await,
        futures::future::Either::Right(_)
    ) {
        child.force_exit();
        let _ = child.wait_future().await;
    }
}

async fn remux_to_mp4(input: &Path, output: &Path, diagnostics: &Path) -> anyhow::Result<()> {
    let temp = output.with_extension("mp4.partial");
    let executable = if Path::new("/.flatpak-info").exists() {
        "/app/bin/gpu-screen-recorder"
    } else {
        "gpu-screen-recorder"
    };
    let args = [
        OsString::from(executable),
        OsString::from("--adrenalina-remux"),
        input.as_os_str().to_owned(),
        temp.as_os_str().to_owned(),
    ];
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
    launcher.set_stderr_file_path(Some(diagnostics));
    let child = launcher.spawn(&args.iter().map(OsString::as_os_str).collect::<Vec<_>>())?;
    child.wait_future().await?;
    if !child_success(&child) || !temp.is_file() || fs::metadata(&temp)?.len() == 0 {
        let mut details = Vec::new();
        if let Ok(file) = File::open(diagnostics) {
            let _ = file.take(8192).read_to_end(&mut details);
        }
        let _ = fs::remove_file(&temp);
        let details = String::from_utf8_lossy(&details).trim().to_owned();
        anyhow::bail!(fl!(I18N, "capture-remux-cli-error", details = details));
    }
    fs::rename(&temp, output)?;
    Ok(())
}

fn child_success(child: &gio::Subprocess) -> bool {
    child.has_exited() && child.exit_status() == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_args_preserve_paths_and_do_not_configure_video() {
        let args = recorder_args(
            Mode::Photo {
                source: "monitor",
                delay: 3,
                crop: false,
                format: CaptureImageFormat::Png,
            },
            false,
            Some(Path::new("/tmp/a token")),
            false,
            Path::new("/tmp/a photo.png"),
        );
        assert_eq!(
            args,
            [
                "-w",
                "portal",
                "-cursor",
                "no",
                "-restore-portal-session",
                "no",
                "-portal-session-token-filepath",
                "/tmp/a token",
                "-o",
                "/tmp/a photo.png",
            ]
        );
    }

    #[test]
    fn video_args_apply_encoding_settings_and_restoration() {
        let args = recorder_args(
            Mode::Video {
                source: "monitor",
                region: true,
                settings: CaptureVideoConfig {
                    codec: crate::config::CaptureCodec::Hevc,
                    fps: crate::config::CaptureFps::Fps30,
                    resolution: crate::config::CaptureResolution::P1080,
                    quality: crate::config::CaptureQuality::Ultra,
                    sound: false,
                    ..Default::default()
                },
            },
            true,
            None,
            true,
            Path::new("/tmp/output.mkv"),
        );
        assert_eq!(
            args,
            [
                "-w",
                "portal",
                "-cursor",
                "yes",
                "-restore-portal-session",
                "yes",
                "-f",
                "30",
                "-k",
                "hevc",
                "-s",
                "1920x1080",
                "-q",
                "ultra",
                "-ac",
                "aac",
                "-fallback-cpu-encoding",
                "yes",
                "-o",
                "/tmp/output.mkv",
            ]
        );
    }

    #[test]
    fn video_args_can_record_microphone_and_system_audio_together() {
        let args = recorder_args(
            Mode::Video {
                source: "monitor",
                region: false,
                settings: CaptureVideoConfig {
                    sound: true,
                    microphone: true,
                    ..Default::default()
                },
            },
            true,
            None,
            false,
            Path::new("/tmp/output.mkv"),
        );
        assert!(args.windows(2).any(|pair| pair == ["-a", "default_output"]));
        assert!(args.windows(2).any(|pair| pair == ["-a", "default_input"]));
    }
}
