// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

use symphonia::{core::codecs::CODEC_TYPE_NULL, default::register_enabled_codecs};

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

use ebur128::EbuR128;
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CodecRegistry, DecoderOptions},
    formats::FormatOptions,
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
};
use symphonia_adapter_libopus::OpusDecoder;
use tokio::{
    sync::{RwLock, Semaphore, broadcast, mpsc},
    task::JoinSet,
};

use super::{
    cache::{AssetCache, CacheEntry},
    command::AssetProcessorCommand,
    data::{AssetData, AssetMetadata},
    handle::AssetProcessorHandle,
};
use crate::manager::ShowModelHandle;
use crate::{event::BackendEvent, model::cue::audio::Decibels};

const WAVEFORM_THRESHOLD: usize = 2000;
const AUDIO_THRESHOLD: f32 = 0.001_f32;

static CODEC_REGISTRY: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut registry = CodecRegistry::new();
    register_enabled_codecs(&mut registry);
    registry.register_all::<OpusDecoder>();
    registry
});

#[derive(Default)]
struct ProcessingEntry {
    orig_paths: HashSet<PathBuf>,
    metadata: Option<AssetMetadata>,
    cancel_flag: Arc<AtomicBool>,
}

impl ProcessingEntry {
    fn with_path(path: PathBuf) -> Self {
        Self {
            orig_paths: HashSet::from([path]),
            metadata: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub struct AssetProcessor {
    model_handle: ShowModelHandle,

    command_rx: mpsc::Receiver<AssetProcessorCommand>,
    event_tx: broadcast::Sender<BackendEvent>,

    cache: Arc<RwLock<AssetCache>>,
    processing: Arc<RwLock<HashMap<PathBuf, ProcessingEntry>>>,
}

impl AssetProcessor {
    pub fn new(
        model_handle: ShowModelHandle,
        event_tx: broadcast::Sender<BackendEvent>,
    ) -> (Self, AssetProcessorHandle) {
        let (command_tx, command_rx) = mpsc::channel::<AssetProcessorCommand>(32);
        let cache = Arc::new(RwLock::new(AssetCache::new()));
        (
            Self {
                model_handle,
                command_rx,
                event_tx,
                cache: cache.clone(),
                processing: Arc::new(RwLock::new(HashMap::new())),
            },
            AssetProcessorHandle { command_tx },
        )
    }

    pub async fn run(mut self) {
        let mut event_rx = self.event_tx.subscribe();
        let (work_tx, mut work_rx) = mpsc::channel::<(PathBuf, Arc<AtomicBool>)>(128);
        let (cache_save_tx, mut cache_save_rx) = mpsc::channel::<(PathBuf, AssetCache)>(32);

        tokio::spawn(async move {
            while let Some((path, cache_snapshot)) = cache_save_rx.recv().await {
                if let Err(e) = cache_snapshot.save(&path).await {
                    log::warn!("Failed to save cache to file. path={:?}, e={}", path, e);
                }
            }
        });

        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);

        let semaphore = Arc::new(Semaphore::new((cores - 1).max(1)));
        let processing_lock = self.processing.clone();
        let cache_lock = self.cache.clone();
        let event_tx = self.event_tx.clone();
        tokio::spawn(async move {
            while let Some((standard_path, cancel_flag)) = work_rx.recv().await {
                let Ok(permit) = semaphore.clone().acquire_owned().await else {
                    break;
                };
                if cancel_flag.load(Ordering::Acquire) {
                    drop(permit);
                    continue;
                }
                let standard_path_clone = standard_path.clone();
                let cache_lock_clone = cache_lock.clone();
                let event_tx_clone = event_tx.clone();
                let processing_lock_clone = processing_lock.clone();
                tokio::spawn(async move {
                    let standard_path_clone_clone = standard_path_clone.clone();
                    let event_tx_clone_clone = event_tx_clone.clone();
                    let processing_lock_clone_clone = processing_lock_clone.clone();
                    let cancel_flag_clone = cancel_flag.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        Self::process_asset(
                            standard_path_clone_clone,
                            event_tx_clone_clone,
                            processing_lock_clone_clone,
                            cancel_flag_clone,
                        )
                        .map_err(|e| e.to_string())
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));

                    {
                        let mut map = processing_lock_clone.write().await;
                        let live = map
                            .get(&standard_path_clone)
                            .is_some_and(|e| Arc::ptr_eq(&e.cancel_flag, &cancel_flag));
                        let entry_opt = if live {
                            map.remove(&standard_path_clone)
                        } else {
                            None
                        };
                        if let Some(entry) = entry_opt {
                            for orig_path in entry.orig_paths {
                                if let Err(e) = event_tx_clone.send(BackendEvent::AssetResult {
                                    path: orig_path,
                                    result: result.clone().map(|e| e.0),
                                }) {
                                    log::error!(
                                        "Failed to send process result to event bus. {}",
                                        e
                                    );
                                }
                            }
                            if let Ok((data, Some(lm))) = &result {
                                cache_lock_clone.write().await.entries.insert(
                                    standard_path_clone.clone(),
                                    CacheEntry {
                                        last_modified: *lm,
                                        data: data.clone(),
                                    },
                                );
                            }
                        }
                    }

                    drop(permit);
                });
            }
        });

        loop {
            tokio::select! {
                result = self.command_rx.recv() => {
                    if let Some(command) = result {
                        match command {
                            AssetProcessorCommand::RequestFileAssetData{path} => {
                                log::info!("Asset Processing requested. file={:?}", path);
                                self.handle_process_file(path, work_tx.clone()).await;
                            }
                        }
                    } else {
                        self.retire_all().await;
                        break;
                    }
                },
                result = event_rx.recv() => {
                    match result {
                        Ok(BackendEvent::ShowModelSaved { path, .. }) => {
                            let snapshot = {
                                let cache_lock = self.cache.read().await;
                                cache_lock.clone()
                            };
                            if let Err(e) = cache_save_tx.send((path, snapshot)).await {
                                log::error!("Failed to enqueue cache save request. e={}", e);
                            }
                        }
                        Ok(BackendEvent::ShowModelLoaded { path, .. }) => {
                            self.retire_all().await;
                            {
                                let mut cache_lock = self.cache.write().await;
                                if let Err(e) = cache_lock.load(&path).await {
                                    log::warn!("Failed to load cache from file. e={}", e);
                                }
                            }
                            self.filter_current_assets().await;
                        }
                        Ok(BackendEvent::ShowModelReset { .. }) => {
                            self.retire_all().await;
                            self.filter_current_assets().await;
                        }
                        Ok(_) => {},
                        Err(broadcast::error::RecvError::Closed) => {
                            self.retire_all().await;
                            break
                        },
                        Err(_) => {
                            log::warn!("Event monitoring receiver Lagged.");
                        }
                    }
                },
            }
        }
    }

    async fn retire_all(&self) {
        let retired = std::mem::take(&mut *self.processing.write().await);
        for e in retired.values() {
            e.cancel_flag.store(true, Ordering::Release);
        }
    }

    async fn handle_process_file(
        &self,
        path: PathBuf,
        work_tx: mpsc::Sender<(PathBuf, Arc<AtomicBool>)>,
    ) {
        let Ok(standard_path) = self.model_handle.get_asset_standard_path(&path).await else {
            if let Err(e) = self.event_tx.send(BackendEvent::AssetResult {
                path,
                result: Err("Failed to resolve path.".to_string()),
            }) {
                log::error!("Failed to send process result to event bus. {}", e);
            }
            return;
        };
        {
            let entry = {
                let cache = self.cache.read().await;
                cache.entries.get(&standard_path).cloned()
            };
            if let Some(entry) = entry {
                let valid = Self::is_cache_entry_valid(&standard_path, entry.last_modified).await;
                if valid {
                    if let Err(e) = self.event_tx.send(BackendEvent::AssetResult {
                        path,
                        result: Ok(entry.data.clone()),
                    }) {
                        log::error!("Failed to send process result to event bus. {}", e);
                    }
                    return;
                } else {
                    self.cache.write().await.entries.remove(&standard_path);
                }
            }
        }
        let cancel_flag = {
            let mut processing = self.processing.write().await;
            if let Some(entry) = processing.get_mut(&standard_path) {
                entry.orig_paths.insert(path.clone());
                if let Some(metadata) = &entry.metadata
                    && let Err(e) = self.event_tx.send(BackendEvent::AssetMetadata {
                        path,
                        data: metadata.clone(),
                    })
                {
                    log::error!("Failed to send metadata to event bus. {}", e);
                }
                return;
            }
            let entry = ProcessingEntry::with_path(path.clone());
            let cancel_flag = entry.cancel_flag.clone();
            processing.insert(standard_path.clone(), entry);
            cancel_flag
        };

        if let Err(e) = work_tx.send((standard_path.clone(), cancel_flag)).await {
            log::error!("Failed to send process request to worker task. e={}", e);
            return;
        }

        log::info!("Asset Processing started. file={:?}", standard_path);
    }

    async fn is_cache_entry_valid(file_path: &PathBuf, last_modified: SystemTime) -> bool {
        match tokio::fs::metadata(file_path).await {
            Ok(metadata) => matches!(metadata.modified(), Ok(m) if m == last_modified),
            Err(_) => false,
        }
    }

    async fn filter_current_assets(&self) {
        let active_paths = self.model_handle.get_all_asset_paths().await;

        let (snapshot, before_count): (Vec<(PathBuf, PathBuf, SystemTime)>, usize) = {
            let mut cache = self.cache.write().await;
            let before_len = cache.entries.len();
            cache.entries.retain(|path, _| active_paths.contains(path));

            (
                cache
                    .entries
                    .iter()
                    .map(|(path, entry)| {
                        (
                            path.clone(),
                            entry.data.metadata.path.clone(),
                            entry.last_modified,
                        )
                    })
                    .collect(),
                before_len,
            )
        };

        let checked_paths: HashSet<PathBuf> = snapshot.iter().map(|(p, _, _)| p.clone()).collect();

        let mut join_set = JoinSet::new();
        for (path, file_path, last_modified) in snapshot {
            join_set.spawn(async move {
                let valid = Self::is_cache_entry_valid(&file_path, last_modified).await;
                (path, valid)
            });
        }

        let mut active_cache_paths = HashSet::new();
        while let Some(result) = join_set.join_next().await {
            if let Ok((path, valid)) = result
                && valid
            {
                active_cache_paths.insert(path);
            }
        }

        let mut cache = self.cache.write().await;
        cache.entries.retain(|path, _| {
            if checked_paths.contains(path) {
                active_cache_paths.contains(path)
            } else {
                true
            }
        });

        let after_count = cache.entries.len();
        log::info!(
            "Asset cache filtered. Freed: {}, Remaining: {}",
            before_count - after_count,
            after_count
        );
    }

    fn process_asset(
        standard_path: PathBuf,
        event_tx: broadcast::Sender<BackendEvent>,
        processing: Arc<RwLock<HashMap<PathBuf, ProcessingEntry>>>,
        cancel_flag: Arc<AtomicBool>,
    ) -> anyhow::Result<(AssetData, Option<SystemTime>)> {
        if cancel_flag.load(Ordering::Acquire) {
            anyhow::bail!("asset processing canceled")
        }
        let src: std::fs::File = std::fs::File::open(&standard_path)?;
        let last_modified = src.metadata().and_then(|m| m.modified());
        let mss = MediaSourceStream::new(Box::new(src), Default::default());

        let mut hint = Hint::new();
        if let Some(ext_osstr) = standard_path.extension()
            && let Some(ext_str) = ext_osstr.to_str()
        {
            hint.with_extension(ext_str);
        }

        let format_opts: FormatOptions = Default::default();
        let metadata_opts: MetadataOptions = Default::default();
        let decoder_opts: DecoderOptions = Default::default();

        let probed =
            symphonia::default::get_probe().format(&hint, mss, &format_opts, &metadata_opts)?;

        let mut format = probed.format;

        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(symphonia::core::errors::Error::Unsupported(
                "No track with supported codec",
            ))?;

        let track_id = track.id;

        let codec_params = track.codec_params.clone();

        let duration = codec_params
            .time_base
            .zip(codec_params.n_frames)
            .map(calc_secs_from_timebase);

        let sample_rate = codec_params
            .sample_rate
            .ok_or_else(|| anyhow::anyhow!("Sample rate not found."))?;
        let mut channel_count = codec_params.channels.map(|channels| channels.count());

        let mut metadata = AssetMetadata {
            path: standard_path.clone(),
            duration,
            channel_count: channel_count.map(|c| c as u16),
            sample_rate,
        };

        {
            let mut processing_guard = processing.blocking_write();
            if cancel_flag.load(Ordering::Acquire) {
                anyhow::bail!("asset processing canceled");
            } else {
                if let Some(entry) = processing_guard.get_mut(&standard_path)
                    && Arc::ptr_eq(&cancel_flag, &entry.cancel_flag)
                {
                    entry.metadata = Some(metadata.clone());
                    for p in &entry.orig_paths {
                        if let Err(e) = event_tx.send(BackendEvent::AssetMetadata {
                            path: p.clone(),
                            data: metadata.clone(),
                        }) {
                            log::error!("Failed to send metadata to event bus. {}", e);
                        }
                    }
                } else {
                    anyhow::bail!("asset processing canceled");
                }
            }
        }

        let mut decoder = CODEC_REGISTRY.make(&codec_params, &decoder_opts)?;

        let total_frames = codec_params.n_frames.unwrap_or(0);

        let frames_per_peak = {
            let default_frames_per_peak = (sample_rate as f64 * 0.1).max(1.0) as u64;
            if total_frames > 0 {
                let calculate_interval = total_frames.div_ceil(WAVEFORM_THRESHOLD as u64);
                default_frames_per_peak.max(calculate_interval)
            } else {
                default_frames_per_peak
            }
        };

        let mut sample_buf = None;
        let mut ebur128 = if let Some(channels) = channel_count {
            Some(EbuR128::new(
                channels as u32,
                sample_rate,
                ebur128::Mode::I,
            )?)
        } else {
            None
        };

        let mut first_audio_frame: Option<u64> = None;
        let mut last_audio_frame: Option<u64> = None;
        let mut max_audio_sample: f32 = 0.0;
        let mut waveform = Vec::with_capacity(WAVEFORM_THRESHOLD);
        let mut frame_index: u64 = 0;
        let mut peak_counter: u64 = 0;
        let mut max_in_current_peak: f32 = 0.0;

        let result = loop {
            if cancel_flag.load(Ordering::Acquire) {
                anyhow::bail!("asset processing canceled");
            }

            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(err) => break Err(err),
            };

            if packet.track_id() != track_id {
                continue;
            }

            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let decoded_spec = *decoded.spec();
                    let channels = decoded_spec.channels.count();
                    if channel_count.is_none() {
                        channel_count = Some(channels)
                    }
                    if ebur128.is_none() {
                        ebur128 = Some(EbuR128::new(
                            decoded_spec.channels.count() as u32,
                            sample_rate,
                            ebur128::Mode::I,
                        )?);
                    }
                    if sample_buf.is_none() {
                        sample_buf = Some(SampleBuffer::<f32>::new(
                            decoded.capacity() as u64,
                            decoded_spec,
                        ));
                    } else if let Some(buffer) = &mut sample_buf
                        && buffer.capacity() < decoded.capacity() * decoded_spec.channels.count()
                    {
                        *buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, decoded_spec);
                    }

                    if let Some(buffer) = &mut sample_buf {
                        buffer.copy_interleaved_ref(decoded);

                        let samples = buffer.samples();

                        if let Some(ebur) = &mut ebur128 {
                            ebur.add_frames_f32(samples)?;
                        }
                        for frame in samples.chunks(channels) {
                            let frame_max = frame
                                .iter()
                                .map(|s| s.abs())
                                .fold(0.0f32, |acc, val| acc.max(val));
                            if frame_max >= AUDIO_THRESHOLD {
                                if first_audio_frame.is_none() {
                                    first_audio_frame = Some(frame_index);
                                }
                                last_audio_frame = Some(frame_index);
                            }
                            max_in_current_peak = max_in_current_peak.max(frame_max);

                            frame_index += 1;
                            peak_counter += 1;
                            if peak_counter >= frames_per_peak {
                                waveform.push(max_in_current_peak);
                                max_audio_sample = max_audio_sample.max(max_in_current_peak);
                                max_in_current_peak = 0.0;
                                peak_counter = 0;
                            }
                        }
                    }
                }
                Err(symphonia::core::errors::Error::DecodeError(_)) => (),
                Err(err) => break Err(err),
            }
        };

        ignore_end_of_stream_error(result)?;
        if let Some(false) = decoder.finalize().verify_ok {
            anyhow::bail!("Asset verification failed: checksum or stream mismatch");
        }

        if peak_counter > 0 {
            waveform.push(max_in_current_peak);
            max_audio_sample = max_audio_sample.max(max_in_current_peak);
        }

        let start_time = codec_params
            .time_base
            .zip(first_audio_frame)
            .map(calc_secs_from_timebase);
        let end_time = codec_params
            .time_base
            .zip(last_audio_frame)
            .map(calc_secs_from_timebase);

        let integrated_lufs = ebur128
            .and_then(|ebur| {
                ebur.loudness_global()
                    .inspect_err(|e| log::warn!("Failed to calculate integrated LUFS: {}", e))
                    .ok()
            })
            .and_then(|lufs| Decibels::new(lufs as f32));

        metadata.channel_count = channel_count.map(|c| c as u16);

        let asset_data = AssetData {
            metadata,
            waveform,
            integrated_lufs,
            peak: Decibels::from_amplitude(max_audio_sample),
            start_time,
            end_time,
        };

        Ok((asset_data, last_modified.ok()))
    }
}

fn calc_secs_from_timebase((base, spans): (symphonia::core::units::TimeBase, u64)) -> f64 {
    let t = base.calc_time(spans);
    t.seconds as f64 + t.frac
}

fn ignore_end_of_stream_error(
    result: symphonia::core::errors::Result<()>,
) -> symphonia::core::errors::Result<()> {
    match result {
        Err(symphonia::core::errors::Error::IoError(err))
            if err.kind() == std::io::ErrorKind::UnexpectedEof
                && err.to_string() == "end of stream" =>
        {
            Ok(())
        }
        _ => result,
    }
}
