use scrap::{Capturer, Display};
use std::{
    env,
    io::{BufRead, BufReader, ErrorKind::WouldBlock, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        attributes: *mut std::ffi::c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut std::ffi::c_void;
    fn Process32FirstW(snapshot: *mut std::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut std::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> *mut std::ffi::c_void;
    fn TerminateProcess(process: *mut std::ffi::c_void, exit_code: u32) -> i32;
    fn GetLastError() -> u32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    base_priority: i32,
    flags: u32,
    executable: [u16; 260],
}

struct InstanceLock(*mut std::ffi::c_void);

impl Drop for InstanceLock {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn ensure_single_instance() -> Result<InstanceLock, Box<dyn std::error::Error>> {
    let name: Vec<u16> = "Local\\ScreenFX-Alienware-Cinema\0"
        .encode_utf16()
        .collect();
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    if handle.is_null() || unsafe { GetLastError() } == 183 {
        return Err("ScreenFX is already running. Stop the existing instance first.".into());
    }
    Ok(InstanceLock(handle))
}

fn terminate_awcc_lighting_processes() -> usize {
    const TH32CS_SNAPPROCESS: u32 = 0x00000002;
    const PROCESS_TERMINATE: u32 = 0x0001;
    let mut terminated = 0;

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot.is_null() || snapshot as isize == -1 {
            return 0;
        }

        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut found = Process32FirstW(snapshot, &mut entry) != 0;
        while found {
            let end = entry
                .executable
                .iter()
                .position(|character| *character == 0)
                .unwrap_or(entry.executable.len());
            let executable = String::from_utf16_lossy(&entry.executable[..end]);
            if executable.eq_ignore_ascii_case("AlienFXSubAgent.exe")
                || executable.eq_ignore_ascii_case("FxDisplayService.exe")
            {
                let process = OpenProcess(PROCESS_TERMINATE, 0, entry.process_id);
                if !process.is_null() {
                    if TerminateProcess(process, 0) != 0 {
                        terminated += 1;
                    }
                    CloseHandle(process);
                }
            }
            found = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }

    terminated
}

fn start_awcc_ownership_guard() {
    terminate_awcc_lighting_processes();
    thread::spawn(|| {
        let mut reported_conflict = false;
        loop {
            let terminated = terminate_awcc_lighting_processes();
            if terminated > 0 && !reported_conflict {
                eprintln!(
                    "AWCC lighting process tried to reclaim the keyboard; ScreenFX kept control."
                );
                reported_conflict = true;
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

#[derive(Clone)]
struct Config {
    fps: u64,
    lighting_fps: u64,
    brightness: f32,
    saturation: f32,
    smoothing: f32,
    preview: bool,
    audio: bool,
    cinema_x: bool,
    cinema_x2: bool,
    cinema_x3: bool,
    cinema_x4: bool,
    cinema_x5: bool,
    cinema_x6: bool,
    cinema_x7: bool,
}
const GRID_X: usize = 10;
const GRID_Y: usize = 6;
const CELLS: usize = GRID_X * GRID_Y;
const TRAILS: usize = 8;
const THEATER_OBJECTS: usize = 6;
const AUDIO_VALUES: usize = 18;

#[derive(Clone, Copy)]
struct SoundTrail {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    color: [f32; 3],
}

#[derive(Clone, Copy)]
struct TheaterObject {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    energy: f32,
    radius: f32,
    age: f32,
    color: [f32; 3],
}

struct DirectBridge {
    child: Child,
    input: ChildStdin,
}

impl DirectBridge {
    fn connect() -> Result<Self, Box<dyn std::error::Error>> {
        start_awcc_ownership_guard();
        thread::sleep(Duration::from_secs(2));
        let exe = env::current_exe()?;
        let bridge: PathBuf = exe
            .parent()
            .ok_or("Cannot locate ScreenFX folder")?
            .join("direct")
            .join("DarfonBridge.exe");
        let mut child = Command::new(&bridge)
            .current_dir(
                bridge
                    .parent()
                    .ok_or("Cannot locate direct bridge folder")?,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("Cannot start {}: {e}", bridge.display()))?;
        let input = child.stdin.take().ok_or("Cannot open AWCC bridge input")?;
        let output = child
            .stdout
            .take()
            .ok_or("Cannot open AWCC bridge output")?;
        let mut ready = String::new();
        BufReader::new(output).read_line(&mut ready)?;
        if !ready.starts_with("READY ") {
            return Err(format!(
                "Direct lighting bridge did not become ready: {}",
                ready.trim()
            )
            .into());
        }
        println!("{}", ready.trim());
        Ok(Self { child, input })
    }

    fn set_colors(&mut self, colors: &[[u8; 3]; CELLS]) -> Result<(), Box<dyn std::error::Error>> {
        writeln!(
            self.input,
            "{}",
            colors
                .iter()
                .map(|color| format!("{:02X}{:02X}{:02X}", color[0], color[1], color[2]))
                .collect::<Vec<_>>()
                .join(",")
        )?;
        self.input.flush()?;
        Ok(())
    }
}

impl Drop for DirectBridge {
    fn drop(&mut self) {
        let _ = self.input.flush();
        let _ = self.child.try_wait();
    }
}

struct AudioLevels {
    peak: AtomicU32,
    left: AtomicU32,
    right: AtomicU32,
    bands: [AtomicU32; 8],
    center: AtomicU32,
    side: AtomicU32,
    directional: [AtomicU32; 3],
    coherence: AtomicU32,
    crest: AtomicU32,
}

fn start_audio_meter() -> Option<(Child, Arc<AudioLevels>)> {
    let exe = env::current_exe().ok()?;
    let meter_path = exe.parent()?.join("audio").join("AudioMeter.exe");
    let mut child = Command::new(meter_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let output = child.stdout.take()?;
    let level = Arc::new(AudioLevels {
        peak: AtomicU32::new(0),
        left: AtomicU32::new(0),
        right: AtomicU32::new(0),
        bands: std::array::from_fn(|_| AtomicU32::new(0)),
        center: AtomicU32::new(0),
        side: AtomicU32::new(0),
        directional: std::array::from_fn(|_| AtomicU32::new(0)),
        coherence: AtomicU32::new(0),
        crest: AtomicU32::new(0),
    });
    let shared = Arc::clone(&level);
    thread::spawn(move || {
        let mut lines = BufReader::new(output).lines();
        if !matches!(lines.next(), Some(Ok(line)) if line.starts_with("READY")) {
            return;
        }
        for line in lines.map_while(Result::ok) {
            let values: Vec<f32> = line
                .split(',')
                .filter_map(|value| value.parse().ok())
                .collect();
            if values.len() >= 13 {
                shared
                    .peak
                    .store(values[0].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                shared
                    .left
                    .store(values[1].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                shared
                    .right
                    .store(values[2].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                for band in 0..8 {
                    shared.bands[band].store(
                        values[band + 3].clamp(0.0, 1.0).to_bits(),
                        Ordering::Relaxed,
                    );
                }
                shared
                    .center
                    .store(values[11].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                shared
                    .side
                    .store(values[12].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                if values.len() >= AUDIO_VALUES {
                    for band in 0..3 {
                        shared.directional[band].store(
                            values[band + 13].clamp(0.0, 1.0).to_bits(),
                            Ordering::Relaxed,
                        );
                    }
                    shared
                        .coherence
                        .store(values[16].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                    shared
                        .crest
                        .store(values[17].clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                }
            }
        }
    });
    Some((child, level))
}

struct CinematicState {
    raw_previous: [[f32; 3]; CELLS],
    audio_envelope: f32,
    audio_floor: f32,
    impact: f32,
    motion: f32,
    sustained: f32,
    wave: f32,
    wave_origin: f32,
    scene_flash: f32,
    cut_cooldown: u8,
    motion_center: f32,
    motion_direction: f32,
    motion_center_y: f32,
    motion_direction_y: f32,
    audio_gain: f32,
    bass_pulse: f32,
    treble_pulse: f32,
    beat_clock: u32,
    last_beat: u32,
    beat_period: f32,
    beat_confidence: f32,
    beat_phase: f32,
    beat_side: bool,
    phrase_energy: f32,
    drop_flash: f32,
    section_energy: f32,
    blackout: f32,
    signature_phase: f32,
    show_frame: u32,
    drop_stage: u8,
    palette_primary: [f32; 3],
    palette_accent: [f32; 3],
    master_loudness: f32,
    master_impact: f32,
    object_x: f32,
    object_y: f32,
    object_radius: f32,
    object_energy: f32,
    dialogue_mix: f32,
    ambience_mix: f32,
    music_mix: f32,
    action_mix: f32,
    spatial_pan: f32,
    spatial_velocity: f32,
    surround_orbit: f32,
    surround_energy: f32,
    height_energy: f32,
    lfe_pressure: f32,
    center_voice: f32,
    spatial_burst: f32,
    projection_field: [[[f32; 3]; GRID_X]; GRID_Y],
    room_tension: f32,
    silence_depth: f32,
    flyby_phase: f32,
    flyby_energy: f32,
    flyby_direction: f32,
    impact_memory: f32,
    dynamic_scale: f32,
    previous_bands: [f32; 8],
    spectral_flux: f32,
    event_phase: f32,
    event_energy: f32,
    event_kind: u8,
    event_cooldown: u8,
    tracked_x: f32,
    tracked_y: f32,
    tracked_vx: f32,
    tracked_vy: f32,
    reflection_energy: f32,
    narrative_energy: f32,
    narrative_velocity: f32,
    anticipation: f32,
    climax: f32,
    climax_phase: f32,
    climax_cooldown: u8,
    afterglow: f32,
    afterglow_color: [f32; 3],
    pacing_phase: f32,
    theater_objects: [TheaterObject; THEATER_OBJECTS],
    theater_cursor: usize,
    room_memory: [[[f32; 3]; GRID_X]; GRID_Y],
    theater_phase: f32,
    auditorium_wave: [[[f32; 3]; GRID_X]; GRID_Y],
    auditorium_previous: [[[f32; 3]; GRID_X]; GRID_Y],
    auditorium_envelopment: f32,
    director_mode: u8,
    director_hold: u8,
    director_transition: f32,
    contrast_reserve: f32,
    foreground_x: f32,
    foreground_velocity: f32,
    impact_sequence_phase: f32,
    impact_sequence_energy: f32,
    score_sweep: f32,
    cinematic_hush: f32,
    trails: [SoundTrail; TRAILS],
    trail_cursor: usize,
}

impl CinematicState {
    fn new() -> Self {
        Self {
            raw_previous: [[0.0; 3]; CELLS],
            audio_envelope: 0.0,
            audio_floor: 0.0,
            impact: 0.0,
            motion: 0.0,
            sustained: 0.0,
            wave: 2.0,
            wave_origin: 0.5,
            scene_flash: 0.0,
            cut_cooldown: 0,
            motion_center: 0.5,
            motion_direction: 0.0,
            motion_center_y: 0.5,
            motion_direction_y: 0.0,
            audio_gain: 2.0,
            bass_pulse: 0.0,
            treble_pulse: 0.0,
            beat_clock: 0,
            last_beat: 0,
            beat_period: 29.0,
            beat_confidence: 0.0,
            beat_phase: 0.0,
            beat_side: false,
            phrase_energy: 0.0,
            drop_flash: 0.0,
            section_energy: 0.0,
            blackout: 0.0,
            signature_phase: 0.0,
            show_frame: 0,
            drop_stage: 0,
            palette_primary: [0.15, 0.35, 0.85],
            palette_accent: [0.95, 0.25, 0.08],
            master_loudness: 0.0,
            master_impact: 0.0,
            object_x: 0.5,
            object_y: 0.82,
            object_radius: 2.0,
            object_energy: 0.0,
            dialogue_mix: 0.0,
            ambience_mix: 1.0,
            music_mix: 0.0,
            action_mix: 0.0,
            spatial_pan: 0.0,
            spatial_velocity: 0.0,
            surround_orbit: 0.0,
            surround_energy: 0.0,
            height_energy: 0.0,
            lfe_pressure: 0.0,
            center_voice: 0.0,
            spatial_burst: 0.0,
            projection_field: [[[0.0; 3]; GRID_X]; GRID_Y],
            room_tension: 0.0,
            silence_depth: 0.0,
            flyby_phase: 1.0,
            flyby_energy: 0.0,
            flyby_direction: 1.0,
            impact_memory: 0.0,
            dynamic_scale: 1.0,
            previous_bands: [0.0; 8],
            spectral_flux: 0.0,
            event_phase: 1.0,
            event_energy: 0.0,
            event_kind: 0,
            event_cooldown: 0,
            tracked_x: 0.5,
            tracked_y: 0.5,
            tracked_vx: 0.0,
            tracked_vy: 0.0,
            reflection_energy: 0.0,
            narrative_energy: 0.0,
            narrative_velocity: 0.0,
            anticipation: 0.0,
            climax: 0.0,
            climax_phase: 1.0,
            climax_cooldown: 0,
            afterglow: 0.0,
            afterglow_color: [0.15, 0.35, 0.85],
            pacing_phase: 0.0,
            theater_objects: [TheaterObject {
                x: 0.5,
                y: 0.5,
                vx: 0.0,
                vy: 0.0,
                energy: 0.0,
                radius: 0.0,
                age: 1.0,
                color: [0.0; 3],
            }; THEATER_OBJECTS],
            theater_cursor: 0,
            room_memory: [[[0.0; 3]; GRID_X]; GRID_Y],
            theater_phase: 0.0,
            auditorium_wave: [[[0.0; 3]; GRID_X]; GRID_Y],
            auditorium_previous: [[[0.0; 3]; GRID_X]; GRID_Y],
            auditorium_envelopment: 0.0,
            director_mode: 1,
            director_hold: 0,
            director_transition: 0.0,
            contrast_reserve: 0.5,
            foreground_x: 0.5,
            foreground_velocity: 0.0,
            impact_sequence_phase: 1.0,
            impact_sequence_energy: 0.0,
            score_sweep: 0.0,
            cinematic_hush: 0.0,
            trails: [SoundTrail {
                x: 0.5,
                y: 1.0,
                vx: 0.0,
                vy: 0.0,
                life: 0.0,
                color: [0.0; 3],
            }; TRAILS],
            trail_cursor: 0,
        }
    }

    fn mix(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        mut audio: [f32; AUDIO_VALUES],
        cinema_x: bool,
        cinema_x2: bool,
        cinema_x3: bool,
        cinema_x4: bool,
        cinema_x5: bool,
        cinema_x6: bool,
        cinema_x7: bool,
    ) {
        self.show_frame = self.show_frame.saturating_add(1);
        let target_gain = (0.62 / audio[0].max(0.025)).clamp(1.0, 8.0);
        self.audio_gain = self.audio_gain * 0.96 + target_gain * 0.04;
        for value in &mut audio {
            *value = ((*value * self.audio_gain - 0.012).max(0.0) * 1.35).clamp(0.0, 1.0);
        }
        let mut motion = 0.0;
        let mut luminance = 0.0;
        let mut motion_x = 0.0;
        let mut motion_y = 0.0;
        let mut palette_sum = [0.0f32; 3];
        let mut palette_weight = 0.0f32;
        let mut accent_candidate = [0.0f32; 3];
        let mut accent_score = 0.0f32;
        let mut strongest_delta = 0.0f32;
        let mut impact_x = 0.5f32;
        let mut impact_y = 0.82f32;
        let previous_motion_center = self.motion_center;
        for cell in 0..CELLS {
            let mut cell_delta = 0.0f32;
            for channel in 0..3 {
                let delta = (grid[cell][channel] - self.raw_previous[cell][channel]).abs();
                motion += delta;
                motion_x += delta * (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
                motion_y += delta * (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
                cell_delta += delta;
                self.raw_previous[cell][channel] = grid[cell][channel];
            }
            if cell_delta > strongest_delta {
                strongest_delta = cell_delta;
                impact_x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
                impact_y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            }
            luminance += grid[cell][0] * 0.2126 + grid[cell][1] * 0.7152 + grid[cell][2] * 0.0722;
            let max_channel = grid[cell].iter().copied().fold(0.0f32, f32::max);
            let min_channel = grid[cell].iter().copied().fold(1.0f32, f32::min);
            let chroma = max_channel - min_channel;
            let weight = chroma.powf(1.4) * (0.25 + max_channel);
            for channel in 0..3 {
                palette_sum[channel] += grid[cell][channel] * weight;
            }
            palette_weight += weight;
            let difference = (0..3)
                .map(|channel| (grid[cell][channel] - self.palette_primary[channel]).abs())
                .sum::<f32>();
            let score = weight * (0.5 + difference);
            if score > accent_score {
                accent_score = score;
                accent_candidate = grid[cell];
            }
        }
        motion /= (CELLS * 3) as f32;
        motion_x /= (motion * (CELLS * 3) as f32).max(0.001);
        motion_y /= (motion * (CELLS * 3) as f32).max(0.001);
        let visual_transient = (strongest_delta * 0.65).clamp(0.0, 1.0);
        self.motion_center = self.motion_center * 0.72 + motion_x.clamp(0.0, 1.0) * 0.28;
        self.motion_direction =
            self.motion_direction * 0.70 + (self.motion_center - previous_motion_center) * 0.30;
        let previous_motion_center_y = self.motion_center_y;
        self.motion_center_y = self.motion_center_y * 0.72 + motion_y.clamp(0.0, 1.0) * 0.28;
        self.motion_direction_y = self.motion_direction_y * 0.70
            + (self.motion_center_y - previous_motion_center_y) * 0.30;
        luminance /= CELLS as f32;
        self.motion = self.motion * 0.80 + motion * 0.20;
        if palette_weight > 0.001 {
            for channel in 0..3 {
                let primary = palette_sum[channel] / palette_weight;
                self.palette_primary[channel] =
                    self.palette_primary[channel] * 0.90 + primary * 0.10;
                self.palette_accent[channel] =
                    self.palette_accent[channel] * 0.88 + accent_candidate[channel] * 0.12;
            }
        }

        let peak = audio[0];
        self.master_loudness = self.master_loudness * 0.97 + peak * 0.03;
        self.audio_floor = self.audio_floor * 0.995 + peak * 0.005;
        let onset = (peak - self.audio_envelope - 0.025).max(0.0);
        self.audio_envelope = if peak > self.audio_envelope {
            self.audio_envelope * 0.35 + peak * 0.65
        } else {
            self.audio_envelope * 0.92 + peak * 0.08
        };
        let new_impact = (onset * 7.0).clamp(0.0, 1.0);
        self.master_impact = (self.master_impact * 0.64).max(new_impact);
        if new_impact > 0.20 {
            let stereo_x = if audio[1] + audio[2] > 0.01 {
                (0.5 + (audio[2] - audio[1]) * 0.65).clamp(0.0, 1.0)
            } else {
                motion_x.clamp(0.0, 1.0)
            };
            let fusion = (0.28 + visual_transient * 0.62).clamp(0.0, 0.90);
            self.wave = 0.0;
            self.wave_origin = stereo_x * (1.0 - fusion) + impact_x * fusion;
            self.object_x = self.wave_origin;
            self.object_y = 0.82 * (1.0 - fusion) + impact_y * fusion;
            self.object_radius = 0.0;
            self.object_energy = new_impact * (0.45 + visual_transient * 0.75);
        }
        self.object_radius += 0.045;
        self.object_energy *= 0.78;
        self.wave += 0.042 + new_impact * 0.033;
        self.impact = (self.impact * 0.72).max(new_impact);
        self.sustained = self.sustained * 0.94 + peak * 0.06;
        let bass_energy = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.10);
        let treble_energy = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.15);
        self.bass_pulse = (self.bass_pulse * 0.70).max(bass_energy);
        self.treble_pulse = (self.treble_pulse * 0.55).max(treble_energy);
        self.beat_clock = self.beat_clock.wrapping_add(1);
        self.phrase_energy = self.phrase_energy * 0.985 + peak * 0.015;
        self.section_energy = self.section_energy * 0.992
            + (peak * 0.45 + bass_energy * 0.35 + treble_energy * 0.20) * 0.008;
        let frames_since_beat = self.beat_clock.wrapping_sub(self.last_beat);
        let beat_trigger =
            bass_energy > 0.34 && bass_energy > self.bass_pulse * 0.88 && frames_since_beat > 12;
        if beat_trigger {
            if frames_since_beat < 45 {
                let interval = frames_since_beat as f32;
                let consistency = (1.0
                    - (interval - self.beat_period).abs() / self.beat_period.max(1.0))
                .clamp(0.0, 1.0);
                self.beat_confidence = self.beat_confidence * 0.72 + consistency * 0.28;
                self.beat_period = self.beat_period * 0.78 + interval * 0.22;
            }
            self.last_beat = self.beat_clock;
            self.beat_side = !self.beat_side;
            self.wave = 0.0;
            self.wave_origin = if self.beat_side { 0.16 } else { 0.84 };
            if self.phrase_energy < 0.20 && peak > 0.45 {
                self.drop_flash = 1.0;
                self.blackout = 1.0;
                self.drop_stage = 6;
            }
            self.trails[self.trail_cursor] = SoundTrail {
                x: if self.beat_side { 0.08 } else { 0.92 },
                y: 1.0,
                vx: if self.beat_side { 0.055 } else { -0.055 },
                vy: -0.075,
                life: 1.0,
                color: [1.0, 0.18, 0.02],
            };
            self.trail_cursor = (self.trail_cursor + 1) % TRAILS;
        }
        if treble_energy > 0.42 && self.treble_pulse < treble_energy + 0.05 {
            self.trails[self.trail_cursor] = SoundTrail {
                x: if audio[1] > audio[2] { 0.95 } else { 0.05 },
                y: 0.08,
                vx: if audio[1] > audio[2] { -0.11 } else { 0.11 },
                vy: 0.0,
                life: 0.75,
                color: [0.05, 0.55, 1.0],
            };
            self.trail_cursor = (self.trail_cursor + 1) % TRAILS;
        }
        for trail in &mut self.trails {
            if trail.life > 0.0 {
                trail.x += trail.vx;
                trail.y += trail.vy;
                trail.vx *= 0.985;
                trail.vy *= 0.985;
                trail.life *= 0.86;
            }
        }
        self.beat_phase = if self.beat_period > 1.0 {
            (frames_since_beat as f32 / self.beat_period).min(1.0)
        } else {
            1.0
        };
        self.drop_flash *= 0.68;
        self.blackout *= 0.42;
        if self.drop_stage > 0 {
            self.drop_stage -= 1;
        }
        self.signature_phase = (self.signature_phase + 0.012 + self.section_energy * 0.015) % 1.0;
        if self.cut_cooldown > 0 {
            self.cut_cooldown -= 1;
        } else if motion > 0.13 {
            self.scene_flash = (motion * 2.2).clamp(0.0, 0.45);
            self.cut_cooldown = 10;
        }
        self.scene_flash *= 0.68;

        // A cinema mix is selective: dialogue, ambience, music, and action
        // each conduct a different subset of the lighting orchestra.
        let dialogue_score = audio[11].powf(0.9)
            * (1.0 - audio[12] * 0.78)
            * (1.0 - bass_energy * 0.62)
            * (1.0 - new_impact * 0.82)
            * (1.0 - (self.motion * 5.0).clamp(0.0, 0.72));
        let ambience_score = 0.10
            + (audio[12] * 0.82 + self.sustained * 0.18)
                * (1.0 - new_impact * 0.68)
                * (1.0 - self.beat_confidence * 0.32);
        let music_score = (self.beat_confidence * 0.58
            + bass_energy * 0.32
            + treble_energy * 0.18
            + self.section_energy * 0.30)
            * (0.38 + peak * 0.62);
        let action_score = (new_impact * (0.62 + visual_transient * 0.58)
            + (self.motion * 5.5).clamp(0.0, 1.0) * 0.30
            + self.scene_flash * 0.72)
            .clamp(0.0, 1.4);
        let mode_total = (dialogue_score + ambience_score + music_score + action_score).max(0.001);
        let dialogue_target = dialogue_score / mode_total;
        let ambience_target = ambience_score / mode_total;
        let music_target = music_score / mode_total;
        let action_target = action_score / mode_total;
        self.dialogue_mix = self.dialogue_mix * 0.86 + dialogue_target * 0.14;
        self.ambience_mix = self.ambience_mix * 0.88 + ambience_target * 0.12;
        self.music_mix = self.music_mix * 0.84 + music_target * 0.16;
        self.action_mix = if action_target > self.action_mix {
            self.action_mix * 0.52 + action_target * 0.48
        } else {
            self.action_mix * 0.78 + action_target * 0.22
        };

        let sound_energy = ((self.audio_envelope - self.audio_floor * 0.35) * 1.4).clamp(0.0, 1.0);
        let scene_energy = (self.motion * 7.0).clamp(0.0, 1.0);
        let adaptive = 0.72 + luminance * 0.20 + sound_energy * 0.26 + scene_energy * 0.16;
        let dialogue_mode = self.dialogue_mix;
        let ambience_mode = self.ambience_mix;
        let music_mode = self.music_mix;
        let action_mode = self.action_mix;
        for (cell, color) in grid.iter_mut().enumerate() {
            let row = cell / GRID_X;
            let column = cell % GRID_X;
            let impact_weight = 0.35 + row as f32 / (GRID_Y - 1) as f32 * 0.65;
            let x = column as f32 / (GRID_X - 1) as f32;
            let y = row as f32 / (GRID_Y - 1) as f32;
            let distance = ((x - self.wave_origin).powi(2) + (1.0 - y).powi(2)).sqrt();
            let wave = (1.0 - (distance - self.wave).abs() * 5.0).clamp(0.0, 1.0)
                * self.impact
                * (0.22 + action_mode * 0.90 + music_mode * 0.20);
            let music_breathe = self.sustained
                * (0.35 + y * 0.65)
                * 0.20
                * (music_mode * 0.82 + ambience_mode * 0.24);
            let band_position = x * 7.0;
            let band_left = band_position.floor() as usize;
            let band_right = (band_left + 1).min(7);
            let band_blend = band_position - band_left as f32;
            let spectral =
                audio[band_left + 3] * (1.0 - band_blend) + audio[band_right + 3] * band_blend;
            let frequency_height = 1.0 - band_position / 7.0;
            let spectral_shape = (1.0 - (y - frequency_height).abs() * 2.6).clamp(0.0, 1.0);
            let spectral_energy = spectral.powf(1.05)
                * spectral_shape
                * 0.62
                * (music_mode * 0.92 + action_mode * 0.34);
            let bass_roll =
                self.bass_pulse * y.powf(1.65) * 0.58 * (music_mode * 0.52 + action_mode * 0.96);
            let treble_glint = self.treble_pulse
                * (1.0 - y).powf(2.0)
                * (0.35 + (((column * 7 + row * 3) % 10) as f32 / 10.0) * 0.65)
                * 0.42
                * (music_mode * 0.62 + action_mode * 0.82 + ambience_mode * 0.12);
            let rhythmic_sweep_center = if self.beat_side {
                self.beat_phase
            } else {
                1.0 - self.beat_phase
            };
            let rhythmic_sweep = (1.0 - (x - rhythmic_sweep_center).abs() * 5.0).clamp(0.0, 1.0)
                * self.beat_confidence
                * bass_energy
                * 0.48
                * music_mode;
            let phrase_lift = self.phrase_energy * (0.35 + y * 0.65) * 0.16 * music_mode;
            let music_presence = audio[0].max(bass_energy).max(treble_energy);
            let radial_distance = ((x - 0.5).powi(2) + (y - 0.58).powi(2)).sqrt();
            let ring_position = self.beat_phase * 0.82;
            let bass_ring = (1.0 - (radial_distance - ring_position).abs() * 6.5).clamp(0.0, 1.0)
                * self.bass_pulse
                * (music_mode * 0.62 + action_mode * 0.82);
            let full_sweep = (1.0 - (x - rhythmic_sweep_center).abs() * 3.0).clamp(0.0, 1.0)
                * bass_energy
                * (0.35 + self.beat_confidence * 0.65)
                * music_mode;
            let spectrum_column = audio[((x * 7.0).round() as usize).min(7) + 3];
            let spectrum_rise = if y > 1.0 - spectrum_column {
                spectrum_column * 0.72 * music_mode
            } else {
                0.0
            };
            let stereo_bias = (audio[2] - audio[1]).clamp(-1.0, 1.0);
            let stereo_wash = if stereo_bias >= 0.0 {
                x * stereo_bias
            } else {
                (1.0 - x) * -stereo_bias
            } * music_presence
                * 0.52
                * (ambience_mode * 0.78 + music_mode * 0.62 + action_mode * 0.24);
            let calm_mode = (1.0 - self.section_energy * 3.0).clamp(0.0, 1.0);
            let rhythm_mode = (1.0 - (self.section_energy - 0.42).abs() * 4.0).clamp(0.0, 1.0);
            let drop_mode = ((self.section_energy - 0.48) * 3.0).clamp(0.0, 1.0);
            let mirrored_position = (self.signature_phase * 2.0 - 1.0).abs();
            let mirrored_wave = (1.0 - ((x - 0.5).abs() * 2.0 - mirrored_position).abs() * 5.0)
                .clamp(0.0, 1.0)
                * drop_mode
                * (0.35 + bass_energy * 0.65)
                * music_mode;
            let horizon = (1.0 - (y - (1.0 - self.signature_phase)).abs() * 5.0).clamp(0.0, 1.0)
                * rhythm_mode
                * (0.25 + treble_energy * 0.75)
                * (music_mode * 0.82 + ambience_mode * 0.16);
            let laser_a = (1.0 - (y - x).abs() * 9.0).clamp(0.0, 1.0);
            let laser_b = (1.0 - (y - (1.0 - x)).abs() * 9.0).clamp(0.0, 1.0);
            let crossing_lasers = (laser_a + laser_b).min(1.0)
                * drop_mode
                * (0.30 + self.beat_confidence * 0.70)
                * (self.signature_phase * std::f32::consts::TAU).sin().abs()
                * (music_mode * 0.70 + action_mode * 0.55);
            let cascade_row =
                ((self.beat_clock / 4) as usize % GRID_Y) as f32 / (GRID_Y - 1) as f32;
            let row_cascade = (1.0 - (y - cascade_row).abs() * 7.5).clamp(0.0, 1.0)
                * rhythm_mode
                * bass_energy
                * music_mode;
            let curtain_edge = (self.signature_phase * 2.0 - 1.0).abs();
            let energy_curtain = (1.0 - ((x - 0.5).abs() * 2.0 - curtain_edge).abs() * 6.0)
                .clamp(0.0, 1.0)
                * drop_mode
                * music_presence
                * (music_mode * 0.78 + action_mode * 0.42);
            let calm_breathe = (self.signature_phase * std::f32::consts::TAU)
                .sin()
                .mul_add(0.5, 0.5)
                * calm_mode
                * 0.16
                * (ambience_mode * 0.72 + dialogue_mode * 0.12);
            let staged_blackout = if self.drop_stage >= 3 { 0.10 } else { 1.0 };
            let staged_release = if self.drop_stage > 0 && self.drop_stage < 3 {
                0.82
            } else {
                0.0
            };
            let intro_progress = (self.show_frame as f32 / 90.0).clamp(0.0, 1.0);
            let intro_scan =
                (1.0 - (x - intro_progress).abs() * 5.0).clamp(0.0, 1.0) * (1.0 - intro_progress);
            let intro_reveal = if intro_progress < 1.0 {
                if x <= intro_progress {
                    0.42 + intro_progress * 0.58
                } else {
                    0.05
                }
            } else {
                1.0
            };
            let show_presence = music_presence * (music_mode * 0.84 + action_mode * 0.38);
            let base_scale = (1.0 - show_presence * 0.46)
                * (1.0 - self.blackout * 0.82)
                * staged_blackout
                * intro_reveal;
            let peripheral = ((x - 0.5).abs() * 2.0).powf(1.4) * 0.16 + y * 0.06;
            let trail_center =
                (self.motion_center - self.motion_direction.signum() * 0.18).clamp(0.0, 1.0);
            let motion_trail = (1.0 - (x - trail_center).abs() * 4.0).clamp(0.0, 1.0)
                * scene_energy
                * self.motion_direction.abs().min(0.25)
                * 1.8
                * action_mode;
            let center_bloom = (1.0 - ((x - 0.5).powi(2) + (y - 0.65).powi(2)).sqrt() * 2.1)
                .clamp(0.0, 1.0)
                * self.impact
                * 0.10
                * action_mode;
            let mut sound_trail = [0.0f32; 3];
            for trail in &self.trails {
                let trail_distance = ((x - trail.x).powi(2) + (y - trail.y).powi(2)).sqrt();
                let trail_glow = (1.0 - trail_distance * 5.5).clamp(0.0, 1.0)
                    * trail.life
                    * (music_mode * 0.72 + action_mode * 0.58);
                for channel in 0..3 {
                    sound_trail[channel] += trail.color[channel] * trail_glow;
                }
            }
            for channel in 0..3 {
                let scene_tint = (if channel == 2 {
                    self.scene_flash * 0.75
                } else {
                    self.scene_flash * 0.45
                }) * action_mode;
                let palette_laser = crossing_lasers * self.palette_accent[channel] * 1.15;
                let palette_curtain = energy_curtain * self.palette_primary[channel] * 1.05;
                let palette_drop = staged_release
                    * self.palette_accent[channel]
                    * 1.20
                    * (music_mode + action_mode);
                color[channel] = (color[channel] * (adaptive + peripheral) * base_scale
                    + wave
                        * impact_weight
                        * if channel == 0 {
                            0.58
                        } else if channel == 1 {
                            0.38
                        } else {
                            0.24
                        }
                    + music_breathe
                    + bass_roll
                        * if channel == 0 {
                            1.0
                        } else if channel == 1 {
                            0.38
                        } else {
                            0.05
                        }
                    + spectral_energy
                        * if channel == 2 {
                            1.0
                        } else if channel == 1 {
                            0.78
                        } else {
                            0.20
                        }
                    + treble_glint
                        * if channel == 2 {
                            1.0
                        } else if channel == 1 {
                            0.72
                        } else {
                            0.10
                        }
                    + rhythmic_sweep
                        * if channel == 0 {
                            0.85
                        } else if channel == 1 {
                            0.42
                        } else {
                            0.18
                        }
                    + phrase_lift
                    + self.drop_flash
                        * (music_mode + action_mode)
                        * if channel == 2 { 0.52 } else { 0.28 }
                    + bass_ring
                        * if channel == 0 {
                            0.90
                        } else if channel == 1 {
                            0.24
                        } else {
                            0.04
                        }
                    + full_sweep
                        * if channel == 2 {
                            0.80
                        } else if channel == 1 {
                            0.48
                        } else {
                            0.16
                        }
                    + spectrum_rise
                        * if channel == 2 {
                            0.70
                        } else if channel == 1 {
                            0.46
                        } else {
                            0.18
                        }
                    + stereo_wash
                        * if channel == 2 {
                            0.58
                        } else if channel == 1 {
                            0.38
                        } else {
                            0.14
                        }
                    + mirrored_wave
                        * if channel == 0 {
                            0.85
                        } else if channel == 2 {
                            0.72
                        } else {
                            0.35
                        }
                    + horizon
                        * if channel == 2 {
                            0.72
                        } else if channel == 1 {
                            0.55
                        } else {
                            0.18
                        }
                    + crossing_lasers
                        * if channel == 2 {
                            0.96
                        } else if channel == 1 {
                            0.38
                        } else {
                            0.12
                        }
                    + row_cascade
                        * if channel == 0 {
                            0.82
                        } else if channel == 1 {
                            0.46
                        } else {
                            0.12
                        }
                    + energy_curtain
                        * if channel == 0 {
                            0.74
                        } else if channel == 2 {
                            0.88
                        } else {
                            0.34
                        }
                    + palette_laser
                    + palette_curtain
                    + palette_drop
                    + calm_breathe
                    + intro_scan
                        * if channel == 2 {
                            0.95
                        } else if channel == 1 {
                            0.48
                        } else {
                            0.12
                        }
                    + staged_release
                        * if channel == 0 {
                            0.78
                        } else if channel == 2 {
                            0.88
                        } else {
                            0.42
                        }
                    + motion_trail
                    + center_bloom
                    + sound_trail[channel] * 0.55
                    + scene_tint)
                    .clamp(0.0, 1.0);
            }
        }

        // Final spatial-lighting master: preserve black level, protect color,
        // and reserve peak brightness for true impacts.
        for (cell, color) in grid.iter_mut().enumerate() {
            let x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
            let y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            let max_channel = color.iter().copied().fold(0.0f32, f32::max);
            let min_channel = color.iter().copied().fold(1.0f32, f32::min);
            let chroma = max_channel - min_channel;
            let spatial_audio = if audio[1] + audio[2] > 0.01 {
                let side = audio[2] / (audio[1] + audio[2]);
                (1.0 - (x - side).abs() * 2.2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let floor = 0.025 + self.master_loudness * 0.025;
            let contrast = 1.18 + self.master_impact * 0.32;
            let impact_ceiling = 0.72 + self.master_impact * 0.28;
            let depth = 0.92 + y * 0.08;
            let object_distance =
                ((x - self.object_x).powi(2) + (y - self.object_y).powi(2)).sqrt();
            let object_shell = (1.0 - (object_distance - self.object_radius).abs() * 8.0)
                .clamp(0.0, 1.0)
                * self.object_energy;
            let center_focus = (1.0 - (x - 0.5).abs() * 3.2).clamp(0.0, 1.0)
                * (1.0 - y * 0.55)
                * audio[11]
                * (0.40 + dialogue_mode * 1.20);
            let surround_field = ((x - 0.5).abs() * 2.0).powf(1.35)
                * (0.35 + y * 0.65)
                * audio[12]
                * (0.30 + ambience_mode * 1.30 + action_mode * 0.42);
            let lfe_floor = ((audio[3] + audio[4]) * 0.5).powf(1.15)
                * y.powf(2.2)
                * (0.22 + music_mode * 0.62 + action_mode * 1.05);
            for channel in 0..3 {
                let saturated = color[channel] + (color[channel] - min_channel) * chroma * 0.22;
                let mastered = ((saturated - floor).max(0.0) * contrast
                    + spatial_audio
                        * self.master_impact
                        * self.palette_accent[channel]
                        * 0.22
                        * action_mode
                    + object_shell * self.palette_primary[channel] * 0.34 * (0.35 + action_mode))
                    + center_focus
                        * if channel == 1 {
                            0.28
                        } else if channel == 2 {
                            0.18
                        } else {
                            0.10
                        }
                    + surround_field * self.palette_accent[channel] * 0.34
                    + lfe_floor * (if channel == 0 { 0.32 } else { 0.06 }) * depth;
                color[channel] = mastered.clamp(0.0, impact_ceiling);
            }
        }

        if cinema_x {
            self.cinema_x_spatial_master(grid, audio);
        }
        if cinema_x2 {
            self.cinema_x2_immersion_master(grid, audio);
        }
        if cinema_x3 {
            self.cinema_x3_object_master(grid, audio);
        }
        if cinema_x4 {
            self.cinema_x4_temporal_director(grid, audio);
        }
        if cinema_x5 {
            self.cinema_x5_virtual_theater(grid, audio);
        }
        if cinema_x6 {
            self.cinema_x6_auditorium_wavefield(grid, audio);
        }
        if cinema_x7 {
            self.cinema_x7_intent_director(grid, audio);
        }
    }

    fn cinema_x_spatial_master(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.05);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.08);
        let stereo_total = (audio[1] + audio[2]).max(0.001);
        let pan_target = ((audio[2] - audio[1]) / stereo_total).clamp(-1.0, 1.0);
        let pan_delta = pan_target - self.spatial_pan;
        self.spatial_velocity = self.spatial_velocity * 0.76 + pan_delta * 0.24;
        self.spatial_pan = self.spatial_pan * 0.80 + pan_target * 0.20;
        self.surround_energy = if audio[12] > self.surround_energy {
            self.surround_energy * 0.45 + audio[12] * 0.55
        } else {
            self.surround_energy * 0.91 + audio[12] * 0.09
        };
        self.height_energy = (self.height_energy * 0.84).max(treble * (0.42 + audio[12] * 0.80));
        self.lfe_pressure = if bass > self.lfe_pressure {
            self.lfe_pressure * 0.38 + bass * 0.62
        } else {
            self.lfe_pressure * 0.87 + bass * 0.13
        };
        self.center_voice = self.center_voice * 0.88 + audio[11] * 0.12;
        self.spatial_burst = (self.spatial_burst * 0.70)
            .max(self.master_impact * (0.40 + self.surround_energy * 0.85));
        self.surround_orbit = (self.surround_orbit
            + 0.010
            + self.surround_energy * 0.030
            + self.spatial_velocity.abs() * 0.055)
            % 1.0;

        let pan_x = (self.spatial_pan * 0.46 + 0.5).clamp(0.04, 0.96);
        let orbit_angle = self.surround_orbit * std::f32::consts::TAU;
        let orbit_x = 0.5 + orbit_angle.cos() * 0.46;
        let orbit_y = 0.58 + orbit_angle.sin() * 0.36;
        let travel_position = if self.spatial_velocity >= 0.0 {
            self.beat_phase
        } else {
            1.0 - self.beat_phase
        };
        let pressure_radius = (self.beat_phase * 0.92 + self.lfe_pressure * 0.08).min(1.0);
        let dialogue_restraint = 1.0 - self.dialogue_mix * 0.16;

        for (cell, color) in grid.iter_mut().enumerate() {
            let x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
            let y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            let front_distance = ((x - pan_x).powi(2) + (y - 0.08).powi(2)).sqrt();
            let front_source = (1.0 - front_distance * 2.7).clamp(0.0, 1.0)
                * audio[0]
                * (0.20 + self.action_mix * 0.42 + self.music_mix * 0.24);
            let center_distance = ((x - 0.5).powi(2) + (y - 0.12).powi(2)).sqrt();
            let center_channel = (1.0 - center_distance * 3.8).clamp(0.0, 1.0)
                * self.center_voice
                * (0.10 + self.dialogue_mix * 0.34);
            let edge = ((x - 0.5).abs() * 2.0).powf(1.6);
            let rear = y.powf(1.8);
            let surround_bed = edge
                * (0.32 + rear * 0.68)
                * self.surround_energy
                * (0.18 + self.ambience_mix * 0.42 + self.action_mix * 0.50);
            let orbit_distance = ((x - orbit_x).powi(2) + (y - orbit_y).powi(2)).sqrt();
            let orbit_source = (1.0 - orbit_distance * 4.2).clamp(0.0, 1.0)
                * self.spatial_burst
                * (0.28 + self.surround_energy * 0.72);
            let canopy = (1.0 - y).powf(2.0) * (0.38 + edge * 0.62);
            let height_layer = canopy
                * self.height_energy
                * (0.16 + self.ambience_mix * 0.30 + self.music_mix * 0.38);
            let radial = ((x - 0.5).powi(2) + (y - 0.78).powi(2)).sqrt();
            let pressure_wave = (1.0 - (radial - pressure_radius).abs() * 7.5).clamp(0.0, 1.0)
                * self.lfe_pressure
                * (0.30 + self.music_mix * 0.50 + self.action_mix * 0.66);
            let seat_pressure = y.powf(2.5)
                * self.lfe_pressure
                * (0.14 + self.music_mix * 0.32 + self.action_mix * 0.44);
            let travel_beam = (1.0 - (x - travel_position).abs() * 6.0).clamp(0.0, 1.0)
                * self.spatial_velocity.abs().min(0.70)
                * (0.25 + self.surround_energy * 0.75);
            let scene_aperture = (1.0 - (x - 0.5).abs() * 2.0).clamp(0.0, 1.0)
                * self.scene_flash
                * (0.18 + self.action_mix * 0.48);

            for channel in 0..3 {
                let warm = if channel == 0 {
                    1.0
                } else if channel == 1 {
                    0.26
                } else {
                    0.04
                };
                let cool = if channel == 2 {
                    1.0
                } else if channel == 1 {
                    0.52
                } else {
                    0.10
                };
                let voice = if channel == 1 {
                    0.34
                } else if channel == 2 {
                    0.22
                } else {
                    0.16
                };
                color[channel] = (color[channel] * dialogue_restraint
                    + front_source * self.palette_primary[channel] * 0.56
                    + center_channel * voice
                    + surround_bed * self.palette_accent[channel] * 0.40
                    + orbit_source * self.palette_accent[channel] * 0.78
                    + height_layer * cool * 0.64
                    + pressure_wave * warm * 0.74
                    + seat_pressure * warm * 0.54
                    + travel_beam * cool * 0.66
                    + scene_aperture * cool * 0.42)
                    .clamp(0.0, 1.0);
            }
        }
    }

    fn cinema_x2_immersion_master(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.05);
        let mid = ((audio[6] + audio[7]) * 0.5).powf(1.08);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.08);
        let activity =
            (audio[0] * 0.34 + bass * 0.24 + mid * 0.14 + treble * 0.10 + self.motion * 4.0 * 0.18)
                .clamp(0.0, 1.0);
        self.room_tension =
            self.room_tension * 0.982 + (bass * 0.45 + mid * 0.35 + activity * 0.20) * 0.018;
        self.silence_depth = self.silence_depth * 0.965 + (1.0 - activity).powf(2.0) * 0.035;

        let impact_rise = (self.master_impact - self.impact_memory).max(0.0);
        if impact_rise > 0.12
            || (self.spatial_velocity.abs() > 0.075 && audio[12] > 0.10 && audio[0] > 0.12)
        {
            self.flyby_phase = 0.0;
            self.flyby_energy =
                (impact_rise * 1.25 + self.spatial_velocity.abs() * 1.8 + audio[12] * 0.32)
                    .clamp(0.0, 1.0);
            self.flyby_direction = if self.spatial_velocity.abs() > 0.025 {
                self.spatial_velocity.signum()
            } else if audio[2] >= audio[1] {
                1.0
            } else {
                -1.0
            };
        }
        self.impact_memory = self.master_impact;
        self.flyby_phase = (self.flyby_phase + 0.028 + self.flyby_energy * 0.026).min(1.0);
        self.flyby_energy *= 0.958;

        // Light from the screen arrives at the far keyboard row first, then
        // travels toward the viewer instead of changing every row at once.
        for row in (1..GRID_Y).rev() {
            for column in 0..GRID_X {
                for channel in 0..3 {
                    self.projection_field[row][column][channel] =
                        self.projection_field[row][column][channel] * 0.46
                            + self.projection_field[row - 1][column][channel] * 0.54;
                }
            }
        }
        for column in 0..GRID_X {
            for channel in 0..3 {
                self.projection_field[0][column][channel] =
                    self.projection_field[0][column][channel] * 0.36 + grid[column][channel] * 0.64;
            }
        }

        let mut average = 0.0f32;
        for color in grid.iter() {
            average += color[0] * 0.2126 + color[1] * 0.7152 + color[2] * 0.0722;
        }
        average /= CELLS as f32;
        let desired_average = (0.105
            + self.master_loudness * 0.11
            + self.music_mix * 0.055
            + self.action_mix * 0.085
            + self.master_impact * 0.15)
            .clamp(0.10, 0.48);
        let scale_target = (desired_average / average.max(0.025)).clamp(0.42, 1.18);
        self.dynamic_scale = self.dynamic_scale * 0.90 + scale_target * 0.10;

        let flyby_x = if self.flyby_direction > 0.0 {
            self.flyby_phase
        } else {
            1.0 - self.flyby_phase
        };
        let flyby_y = 0.12 + (self.flyby_phase * std::f32::consts::PI).sin().max(0.0) * 0.70;
        let projection_mix =
            (0.08 + self.motion * 2.4 + self.ambience_mix * 0.08 + self.action_mix * 0.16)
                .clamp(0.08, 0.38);
        let quiet_dimming = 1.0 - self.silence_depth.clamp(0.0, 1.0) * 0.34;
        let tension_pulse = ((self.signature_phase * std::f32::consts::TAU).sin() * 0.5 + 0.5)
            * self.room_tension
            * (0.025 + self.ambience_mix * 0.045);
        let impact_radius = (self.object_radius * 1.35).min(1.20);

        for (cell, color) in grid.iter_mut().enumerate() {
            let row = cell / GRID_X;
            let column = cell % GRID_X;
            let x = column as f32 / (GRID_X - 1) as f32;
            let y = row as f32 / (GRID_Y - 1) as f32;
            let delayed = self.projection_field[row][column];
            let edge = ((x - 0.5).abs() * 2.0).powf(1.55);
            let room_wrap = edge
                * (0.25 + y * 0.75)
                * self.surround_energy
                * (0.08 + self.ambience_mix * 0.14 + self.action_mix * 0.18);
            let flyby_distance = ((x - flyby_x).powi(2) + (y - flyby_y).powi(2)).sqrt();
            let flyby_core = (1.0 - flyby_distance * 5.4).clamp(0.0, 1.0)
                * self.flyby_energy
                * (0.55 + audio[12] * 0.45);
            let flyby_wake = (1.0 - (x - flyby_x).abs() * 2.4).clamp(0.0, 1.0)
                * (1.0 - y)
                * self.flyby_energy
                * 0.20;
            let object_distance =
                ((x - self.object_x).powi(2) + (y - self.object_y).powi(2)).sqrt();
            let room_impact = (1.0 - (object_distance - impact_radius).abs() * 8.5).clamp(0.0, 1.0)
                * self.object_energy
                * (0.36 + self.action_mix * 0.64);
            let near_field = y.powf(2.8)
                * self.lfe_pressure
                * (0.06 + self.music_mix * 0.12 + self.action_mix * 0.20);
            let height_reflection = (1.0 - y).powf(2.2)
                * (0.25 + edge * 0.75)
                * self.height_energy
                * (0.05 + self.ambience_mix * 0.12 + self.music_mix * 0.10);
            let center_calm = (1.0 - (x - 0.5).abs() * 3.0).clamp(0.0, 1.0)
                * (1.0 - y * 0.65)
                * self.dialogue_mix
                * 0.05;

            for channel in 0..3 {
                let warm = if channel == 0 {
                    1.0
                } else if channel == 1 {
                    0.24
                } else {
                    0.035
                };
                let cool = if channel == 2 {
                    1.0
                } else if channel == 1 {
                    0.46
                } else {
                    0.08
                };
                let base = color[channel] * self.dynamic_scale * quiet_dimming;
                let projected = base * (1.0 - projection_mix)
                    + delayed[channel] * projection_mix * (0.86 + activity * 0.20);
                let enhanced = projected
                    + room_wrap * self.palette_accent[channel] * 0.42
                    + flyby_core * self.palette_accent[channel] * 0.92
                    + flyby_wake * cool
                    + room_impact * self.palette_primary[channel] * 0.78
                    + near_field * warm
                    + height_reflection * cool
                    + tension_pulse * self.palette_primary[channel]
                    + center_calm * if channel == 1 { 0.30 } else { 0.12 };
                let ceiling = (0.62
                    + self.master_loudness * 0.12
                    + self.master_impact * 0.26
                    + flyby_core * 0.18)
                    .clamp(0.64, 1.0);
                color[channel] = enhanced.max(0.0).powf(1.06).min(ceiling);
            }
        }
    }

    fn cinema_x3_object_master(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let mut flux = [0.0f32; 8];
        for band in 0..8 {
            flux[band] = (audio[band + 3] - self.previous_bands[band]).max(0.0);
            self.previous_bands[band] = self.previous_bands[band] * 0.38 + audio[band + 3] * 0.62;
        }
        let bass_flux = (flux[0] + flux[1] + flux[2]) / 3.0;
        let mid_flux = (flux[3] + flux[4]) * 0.5;
        let treble_flux = (flux[5] + flux[6] + flux[7]) / 3.0;
        let total_flux = (bass_flux * 0.42 + mid_flux * 0.30 + treble_flux * 0.28).clamp(0.0, 1.0);
        self.spectral_flux = self.spectral_flux * 0.74 + total_flux * 0.26;

        let visual_event = (self.motion * 4.8 + self.scene_flash * 0.62).clamp(0.0, 1.0);
        let trigger =
            (total_flux * 2.8 + self.master_impact * 0.72 + visual_event * 0.36).clamp(0.0, 1.0);
        if self.event_cooldown > 0 {
            self.event_cooldown -= 1;
        }
        let real_transient =
            total_flux > 0.035 || self.master_impact > 0.28 || self.scene_flash > 0.16;
        if real_transient
            && self.event_cooldown == 0
            && trigger > 0.28
            && (self.event_phase > 0.55 || trigger > self.event_energy * 1.42)
        {
            self.event_phase = 0.0;
            self.event_energy = trigger;
            self.event_kind = if bass_flux > mid_flux * 1.28 && bass_flux > treble_flux * 1.20 {
                1
            } else if treble_flux > bass_flux * 1.28 && treble_flux > mid_flux * 1.20 {
                3
            } else {
                2
            };
            self.reflection_energy = trigger;
            self.event_cooldown = 15;
        }
        self.event_phase = (self.event_phase + 0.020 + self.event_energy * 0.018).min(1.0);
        self.event_energy *= 0.972;
        self.reflection_energy *= 0.982;

        // Fuse visual motion with stereo direction, then keep the object moving
        // after a single frame so the lighting reads as a trajectory.
        let stereo_x = (0.5 + self.spatial_pan * 0.48).clamp(0.0, 1.0);
        let target_x = (self.motion_center * 0.62 + stereo_x * 0.38 + self.motion_direction * 1.6)
            .clamp(0.0, 1.0);
        let target_y = (self.motion_center_y * 0.72
            + (0.52 - self.master_impact * 0.26) * 0.28
            + self.motion_direction_y * 1.5)
            .clamp(0.0, 1.0);
        self.tracked_vx = self.tracked_vx * 0.78 + (target_x - self.tracked_x) * 0.22;
        self.tracked_vy = self.tracked_vy * 0.78 + (target_y - self.tracked_y) * 0.22;
        self.tracked_x = (self.tracked_x + self.tracked_vx).clamp(0.0, 1.0);
        self.tracked_y = (self.tracked_y + self.tracked_vy).clamp(0.0, 1.0);

        let phase = self.event_phase;
        let ignition = (1.0 - phase * 9.0).clamp(0.0, 1.0) * self.event_energy;
        let pressure = (1.0 - (phase - 0.30).abs() * 3.8).clamp(0.0, 1.0) * self.reflection_energy;
        let rear_echo = (1.0 - (phase - 0.62).abs() * 4.2).clamp(0.0, 1.0) * self.reflection_energy;
        let height_return =
            (1.0 - (phase - 0.84).abs() * 7.0).clamp(0.0, 1.0) * self.reflection_energy;
        let pressure_radius = phase * 1.18;
        let velocity = (self.tracked_vx.powi(2) + self.tracked_vy.powi(2))
            .sqrt()
            .min(0.32);
        let tail_x = (self.tracked_x - self.tracked_vx.signum() * 0.24).clamp(0.0, 1.0);
        let tail_y = (self.tracked_y - self.tracked_vy.signum() * 0.18).clamp(0.0, 1.0);

        for (cell, color) in grid.iter_mut().enumerate() {
            let x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
            let y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            let object_distance =
                ((x - self.tracked_x).powi(2) + (y - self.tracked_y).powi(2)).sqrt();
            let object_core =
                (1.0 - object_distance * 4.8).clamp(0.0, 1.0) * (0.18 + self.event_energy * 0.82);
            let tail_distance = ((x - tail_x).powi(2) + (y - tail_y).powi(2)).sqrt();
            let motion_wake = (1.0 - tail_distance * 3.4).clamp(0.0, 1.0)
                * velocity
                * 2.2
                * (0.30 + self.action_mix * 0.70);
            let radial = ((x - self.tracked_x).powi(2) + (y - self.tracked_y).powi(2)).sqrt();
            let pressure_shell =
                (1.0 - (radial - pressure_radius).abs() * 8.0).clamp(0.0, 1.0) * pressure;
            let edge = ((x - 0.5).abs() * 2.0).powf(1.5);
            let rear_reflection = edge * y.powf(1.7) * rear_echo;
            let ceiling_reflection =
                edge * (1.0 - y).powf(2.0) * height_return * (0.35 + self.height_energy * 0.65);
            let ignition_focus = (1.0 - object_distance * 7.0).clamp(0.0, 1.0) * ignition;
            let content_lock = (1.0 - object_distance * 2.0).clamp(0.0, 1.0) * 0.08;

            for channel in 0..3 {
                let signature = match self.event_kind {
                    1 => {
                        if channel == 0 {
                            0.82
                        } else if channel == 1 {
                            0.30
                        } else {
                            0.08
                        }
                    }
                    3 => {
                        if channel == 2 {
                            0.88
                        } else if channel == 1 {
                            0.56
                        } else {
                            0.12
                        }
                    }
                    _ => self.palette_primary[channel],
                };
                let event_color = self.palette_accent[channel] * 0.62 + signature * 0.38;
                color[channel] = (color[channel] * (1.0 - content_lock)
                    + self.palette_primary[channel] * content_lock
                    + object_core * self.palette_primary[channel] * 0.38
                    + motion_wake * event_color * 0.44
                    + ignition_focus * event_color * 0.78
                    + pressure_shell * event_color * 0.54
                    + rear_reflection * self.palette_accent[channel] * 0.38
                    + ceiling_reflection * event_color * 0.34)
                    .clamp(0.0, 1.0);
            }
        }
    }

    fn cinema_x4_temporal_director(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.05);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.08);
        let energy_target = (audio[0] * 0.30
            + bass * 0.19
            + treble * 0.10
            + self.spectral_flux * 0.18
            + (self.motion * 5.0).clamp(0.0, 1.0) * 0.13
            + self.action_mix * 0.10)
            .clamp(0.0, 1.0);
        let velocity = energy_target - self.narrative_energy;
        self.narrative_velocity = self.narrative_velocity * 0.86 + velocity * 0.14;
        self.narrative_energy = self.narrative_energy * 0.965 + energy_target * 0.035;

        let anticipation_target = ((self.narrative_velocity.max(0.0) * 8.0
            + self.room_tension * 0.28
            + self.beat_confidence * bass * 0.24)
            * (1.0 - self.master_impact * 0.78))
            .clamp(0.0, 0.82);
        if anticipation_target > self.anticipation {
            self.anticipation = self.anticipation * 0.72 + anticipation_target * 0.28;
        } else {
            self.anticipation = self.anticipation * 0.94 + anticipation_target * 0.06;
        }

        if self.climax_cooldown > 0 {
            self.climax_cooldown -= 1;
        }
        let climax_trigger =
            (self.master_impact * 0.76 + self.scene_flash * 0.72 + self.event_energy * 0.34)
                .clamp(0.0, 1.0);
        if self.climax_cooldown == 0
            && climax_trigger > 0.36
            && (self.anticipation > 0.09 || self.scene_flash > 0.20)
        {
            self.climax = climax_trigger;
            self.climax_phase = 0.0;
            self.climax_cooldown = 24;
            self.afterglow = climax_trigger;
            for channel in 0..3 {
                self.afterglow_color[channel] =
                    self.palette_primary[channel] * 0.62 + self.palette_accent[channel] * 0.38;
            }
            self.anticipation *= 0.18;
        }
        self.climax_phase = (self.climax_phase + 0.026 + self.climax * 0.018).min(1.0);
        self.climax *= 0.955;
        self.afterglow *= 0.986;
        self.pacing_phase = (self.pacing_phase + 0.004 + self.narrative_energy * 0.010) % 1.0;

        let breath = (self.pacing_phase * std::f32::consts::TAU)
            .sin()
            .mul_add(0.5, 0.5);
        let convergence_radius = (0.92 - self.anticipation * 0.72).clamp(0.18, 0.92);
        let shock = (1.0 - self.climax_phase * 8.5).clamp(0.0, 1.0) * self.climax;
        let expansion_radius = self.climax_phase * 1.15;
        let expansion =
            (1.0 - (self.climax_phase - 0.26).abs() * 3.3).clamp(0.0, 1.0) * self.climax;
        let release =
            (1.0 - (self.climax_phase - 0.68).abs() * 2.5).clamp(0.0, 1.0) * self.afterglow;
        let quiet = (1.0 - self.narrative_energy * 1.8).clamp(0.0, 1.0);

        for (cell, color) in grid.iter_mut().enumerate() {
            let x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
            let y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            let tracked_distance =
                ((x - self.tracked_x).powi(2) + (y - self.tracked_y).powi(2)).sqrt();
            let center_distance = ((x - 0.5).powi(2) + (y - 0.55).powi(2)).sqrt();
            let edge = ((x - 0.5).abs() * 2.0).powf(1.5);
            let convergence = (1.0 - (tracked_distance - convergence_radius).abs() * 7.0)
                .clamp(0.0, 1.0)
                * self.anticipation;
            let anticipation_focus =
                (1.0 - tracked_distance * 3.2).clamp(0.0, 1.0) * self.anticipation;
            let shock_focus = (1.0 - tracked_distance * 4.5).clamp(0.0, 1.0) * shock;
            let expansion_shell = (1.0 - (tracked_distance - expansion_radius).abs() * 7.4)
                .clamp(0.0, 1.0)
                * expansion;
            let afterglow_wave = (1.0
                - (center_distance - (1.0 - self.climax_phase) * 0.78).abs() * 4.0)
                .clamp(0.0, 1.0)
                * release;
            let room_breathe = (0.25 + edge * 0.75)
                * (0.20 + y * 0.80)
                * breath
                * quiet
                * self.ambience_mix
                * 0.055;
            let temporal_dim =
                (1.0 - self.anticipation * (0.12 + edge * 0.24) - quiet * 0.08).clamp(0.58, 1.0);

            for channel in 0..3 {
                let clean_flash = if channel == 1 {
                    0.72
                } else if channel == 2 {
                    0.82
                } else {
                    0.62
                };
                color[channel] = (color[channel] * temporal_dim
                    + convergence * self.palette_accent[channel] * 0.30
                    + anticipation_focus * self.palette_primary[channel] * 0.16
                    + shock_focus * clean_flash * 0.82
                    + expansion_shell * self.palette_accent[channel] * 0.58
                    + afterglow_wave * self.afterglow_color[channel] * 0.46
                    + room_breathe * self.palette_primary[channel])
                    .clamp(0.0, 1.0);
            }
        }
    }

    fn cinema_x5_virtual_theater(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.05);
        let mid = ((audio[6] + audio[7]) * 0.5).powf(1.06);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.08);
        let stereo_total = (audio[1] + audio[2]).max(0.001);
        let stereo_x = (audio[2] / stereo_total).clamp(0.0, 1.0);
        let object_trigger =
            (self.spectral_flux * 1.75 + self.master_impact * 0.62 + self.scene_flash * 0.44)
                .clamp(0.0, 1.0);

        // X3 opens the event window at 15. Spawn once on that leading edge so
        // a cinematic hit becomes one readable moving source, not a bright
        // stack of near-identical objects created across consecutive frames.
        if object_trigger > 0.20 && self.event_cooldown == 15 {
            let dominant = if bass > mid * 1.12 && bass > treble * 1.08 {
                1
            } else if treble > bass * 1.12 && treble > mid * 1.08 {
                3
            } else {
                2
            };
            let source_y = match dominant {
                1 => 0.90,
                3 => 0.10,
                _ => self.motion_center_y.clamp(0.15, 0.82),
            };
            let source_x = (stereo_x * 0.56 + self.motion_center * 0.44).clamp(0.04, 0.96);
            let direction_x =
                ((stereo_x - 0.5) * 0.13 + self.motion_direction * 0.7).clamp(-0.12, 0.12);
            let direction_y = match dominant {
                1 => -0.045,
                3 => 0.035,
                _ => self.motion_direction_y.clamp(-0.05, 0.05),
            };
            let signature = match dominant {
                1 => [1.0, 0.28, 0.06],
                3 => [0.08, 0.58, 1.0],
                _ => self.palette_accent,
            };
            let color = std::array::from_fn(|channel| {
                self.palette_primary[channel] * 0.35 + signature[channel] * 0.65
            });
            self.theater_objects[self.theater_cursor] = TheaterObject {
                x: source_x,
                y: source_y,
                vx: direction_x,
                vy: direction_y,
                energy: object_trigger,
                radius: 0.035,
                age: 0.0,
                color,
            };
            self.theater_cursor = (self.theater_cursor + 1) % THEATER_OBJECTS;
        }

        for object in &mut self.theater_objects {
            if object.energy <= 0.003 {
                continue;
            }
            object.x += object.vx;
            object.y += object.vy;
            if object.x < 0.0 || object.x > 1.0 {
                object.x = object.x.clamp(0.0, 1.0);
                object.vx *= -0.72;
                object.energy *= 0.84;
            }
            if object.y < 0.0 || object.y > 1.0 {
                object.y = object.y.clamp(0.0, 1.0);
                object.vy *= -0.68;
                object.energy *= 0.82;
            }
            object.vx *= 0.988;
            object.vy *= 0.988;
            object.radius = (object.radius + 0.010 + object.energy * 0.004).min(0.62);
            object.age = (object.age + 0.018).min(1.0);
            object.energy *= 0.976;
        }

        // The theater has persistent surfaces. Light deposited at the rear and
        // sides diffuses through the room instead of vanishing next frame.
        let previous_memory = self.room_memory;
        for row in 0..GRID_Y {
            for column in 0..GRID_X {
                for channel in 0..3 {
                    let mut neighbor_sum = 0.0;
                    let mut neighbors = 0.0f32;
                    if row > 0 {
                        neighbor_sum += previous_memory[row - 1][column][channel];
                        neighbors += 1.0;
                    }
                    if row + 1 < GRID_Y {
                        neighbor_sum += previous_memory[row + 1][column][channel];
                        neighbors += 1.0;
                    }
                    if column > 0 {
                        neighbor_sum += previous_memory[row][column - 1][channel];
                        neighbors += 1.0;
                    }
                    if column + 1 < GRID_X {
                        neighbor_sum += previous_memory[row][column + 1][channel];
                        neighbors += 1.0;
                    }
                    self.room_memory[row][column][channel] = previous_memory[row][column][channel]
                        * 0.91
                        + neighbor_sum / neighbors.max(1.0) * 0.045;
                }
            }
        }
        self.theater_phase = (self.theater_phase + 0.006 + self.narrative_energy * 0.008) % 1.0;
        let room_breath = (self.theater_phase * std::f32::consts::TAU)
            .sin()
            .mul_add(0.5, 0.5);

        for (cell, color) in grid.iter_mut().enumerate() {
            let row = cell / GRID_X;
            let column = cell % GRID_X;
            let x = column as f32 / (GRID_X - 1) as f32;
            let y = row as f32 / (GRID_Y - 1) as f32;
            let edge = ((x - 0.5).abs() * 2.0).powf(1.5);
            let mut object_light = [0.0f32; 3];
            let mut reflection_light = [0.0f32; 3];

            for object in &self.theater_objects {
                if object.energy <= 0.003 {
                    continue;
                }
                let distance = ((x - object.x).powi(2) + (y - object.y).powi(2)).sqrt();
                let core = (1.0 - distance * 5.0).clamp(0.0, 1.0)
                    * object.energy
                    * (1.0 - object.age * 0.55);
                let shell = (1.0 - (distance - object.radius).abs() * 8.0).clamp(0.0, 1.0)
                    * object.energy
                    * (0.35 + object.age * 0.65);
                let left_reflection = (1.0 - (x + object.x).abs() * 2.3).clamp(0.0, 1.0);
                let right_reflection =
                    (1.0 - ((1.0 - x) + (1.0 - object.x)).abs() * 2.3).clamp(0.0, 1.0);
                let rear_reflection =
                    (1.0 - ((1.0 - y) + (1.0 - object.y)).abs() * 2.0).clamp(0.0, 1.0);
                let reflected = (left_reflection + right_reflection + rear_reflection).min(1.0)
                    * object.energy
                    * object.age
                    * 0.24;
                for channel in 0..3 {
                    object_light[channel] += object.color[channel] * (core * 0.65 + shell * 0.48);
                    reflection_light[channel] += object.color[channel] * reflected;
                }
            }

            for channel in 0..3 {
                let deposit = (reflection_light[channel] * 0.10
                    + object_light[channel] * edge * y * 0.025)
                    .clamp(0.0, 0.08);
                self.room_memory[row][column][channel] =
                    (self.room_memory[row][column][channel] + deposit).clamp(0.0, 0.28);
                let room_presence = self.room_memory[row][column][channel]
                    * (0.28 + self.ambience_mix * 0.45 + self.action_mix * 0.22)
                    * (0.82 + room_breath * 0.18);
                color[channel] = (color[channel]
                    + object_light[channel] * 0.34
                    + reflection_light[channel] * 0.42
                    + room_presence)
                    .clamp(0.0, 1.0);
            }
        }
    }

    fn cinema_x6_auditorium_wavefield(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.08);
        let mid = ((audio[6] + audio[7]) * 0.5).powf(1.06);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.10);
        let stereo_total = (audio[1] + audio[2]).max(0.001);
        let stereo_x = (audio[2] / stereo_total).clamp(0.0, 1.0);
        let bass_x = if audio[13] > 0.001 {
            audio[13]
        } else {
            stereo_x
        };
        let mid_x = if audio[14] > 0.001 {
            audio[14]
        } else {
            stereo_x
        };
        let treble_x = if audio[15] > 0.001 {
            audio[15]
        } else {
            stereo_x
        };
        let center = audio[11].powf(1.08);
        let side = audio[12].powf(1.05);
        self.auditorium_envelopment = self.auditorium_envelopment * 0.91
            + (side * 0.62 + self.ambience_mix * 0.24 + self.action_mix * 0.14) * 0.09;

        // A damped 2D wave equation gives each sound a real arrival time.
        // Missing neighbors reuse the boundary cell, creating a soft reflection
        // instead of allowing energy to disappear at the keyboard's edges.
        let current = self.auditorium_wave;
        let previous = self.auditorium_previous;
        let mut next = [[[0.0f32; 3]; GRID_X]; GRID_Y];
        let damping = 0.912 + self.ambience_mix * 0.020;
        let propagation = 0.185 + self.action_mix * 0.025;
        for row in 0..GRID_Y {
            for column in 0..GRID_X {
                for channel in 0..3 {
                    let center_value = current[row][column][channel];
                    let north = if row > 0 {
                        current[row - 1][column][channel]
                    } else {
                        center_value
                    };
                    let south = if row + 1 < GRID_Y {
                        current[row + 1][column][channel]
                    } else {
                        center_value
                    };
                    let west = if column > 0 {
                        current[row][column - 1][channel]
                    } else {
                        center_value
                    };
                    let east = if column + 1 < GRID_X {
                        current[row][column + 1][channel]
                    } else {
                        center_value
                    };
                    let laplacian = north + south + west + east - center_value * 4.0;
                    let velocity = center_value - previous[row][column][channel];
                    next[row][column][channel] =
                        ((center_value + velocity * damping + laplacian * propagation) * 0.985)
                            .clamp(-0.72, 0.72);
                }
            }
        }

        let event_energy = if self.event_cooldown == 15 {
            (self.event_energy * 0.72 + self.master_impact * 0.38).clamp(0.0, 0.92)
        } else {
            0.0
        };
        let event_y = match self.event_kind {
            1 => 0.92,
            3 => 0.08,
            _ => self.tracked_y,
        };
        let event_signature = match self.event_kind {
            1 => [1.0, 0.16, 0.025],
            3 => [0.025, 0.48, 1.0],
            _ => self.palette_accent,
        };
        let sources = [
            (self.tracked_x, event_y, event_energy, 0.20, event_signature),
            (
                bass_x,
                0.98,
                bass * (0.025 + self.music_mix * 0.024 + self.action_mix * 0.030),
                0.24,
                [1.0, 0.12, 0.018],
            ),
            (
                0.5,
                0.04,
                center * (0.018 + self.dialogue_mix * 0.028),
                0.18,
                [0.28, 0.62, 1.0],
            ),
            (
                treble_x,
                0.05,
                treble * (0.018 + self.music_mix * 0.022),
                0.16,
                [0.025, 0.46, 1.0],
            ),
            (
                (self.tracked_x * 0.38 + mid_x * 0.62).clamp(0.0, 1.0),
                0.34,
                mid * (0.012 + self.music_mix * 0.018 + self.dialogue_mix * 0.010),
                0.20,
                self.palette_primary,
            ),
            (
                0.01,
                0.56,
                side * (0.014 + self.auditorium_envelopment * 0.022),
                0.18,
                self.palette_accent,
            ),
            (
                0.99,
                0.56,
                side * (0.014 + self.auditorium_envelopment * 0.022),
                0.18,
                self.palette_accent,
            ),
        ];
        for (source_x, source_y, energy, radius, source_color) in sources {
            if energy <= 0.001 {
                continue;
            }
            for row in 0..GRID_Y {
                let y = row as f32 / (GRID_Y - 1) as f32;
                for column in 0..GRID_X {
                    let x = column as f32 / (GRID_X - 1) as f32;
                    let distance = ((x - source_x).powi(2) + (y - source_y).powi(2)).sqrt();
                    let injection = (1.0 - distance / radius).clamp(0.0, 1.0) * energy;
                    for channel in 0..3 {
                        next[row][column][channel] = (next[row][column][channel]
                            + source_color[channel] * injection)
                            .clamp(-0.72, 0.72);
                    }
                }
            }
        }
        self.auditorium_previous = current;
        self.auditorium_wave = next;

        let quiet = (1.0 - self.master_loudness * 2.4).clamp(0.0, 1.0);
        let stage_contrast = (1.0 - quiet * 0.055 - self.anticipation * 0.035).clamp(0.86, 1.0);
        for (cell, color) in grid.iter_mut().enumerate() {
            let row = cell / GRID_X;
            let column = cell % GRID_X;
            let x = column as f32 / (GRID_X - 1) as f32;
            let y = row as f32 / (GRID_Y - 1) as f32;
            let wall = ((x - 0.5).abs() * 2.0).powf(1.7);
            let seat = y.powf(2.0);
            for channel in 0..3 {
                let pressure = next[row][column][channel].abs();
                let velocity = (next[row][column][channel] - current[row][column][channel]).abs();
                let traveling_front = pressure * 0.20 + velocity * 1.32;
                let wall_return =
                    velocity * wall * self.auditorium_envelopment * self.palette_accent[channel];
                let seat_kick = velocity * seat * bass * if channel == 0 { 0.68 } else { 0.055 };
                color[channel] = (color[channel] * stage_contrast
                    + traveling_front * (0.38 + self.action_mix * 0.25)
                    + wall_return * 0.32
                    + seat_kick)
                    .clamp(0.0, 1.0);
            }
        }
    }

    fn cinema_x7_intent_director(
        &mut self,
        grid: &mut [[f32; 3]; CELLS],
        audio: [f32; AUDIO_VALUES],
    ) {
        let bass = ((audio[3] + audio[4] + audio[5]) / 3.0).powf(1.08);
        let mid = ((audio[6] + audio[7]) * 0.5).powf(1.06);
        let treble = ((audio[8] + audio[9] + audio[10]) / 3.0).powf(1.10);
        let bass_x = if bass > 0.008 {
            audio[13]
        } else {
            self.foreground_x
        };
        let mid_x = if mid > 0.008 {
            audio[14]
        } else {
            self.foreground_x
        };
        let treble_x = if treble > 0.008 {
            audio[15]
        } else {
            self.foreground_x
        };
        let coherence = audio[16];
        let crest = audio[17];

        let scores = [
            self.dialogue_mix * 0.92 + audio[11] * coherence * 0.48,
            self.ambience_mix * 0.82 + audio[12] * 0.56,
            self.music_mix * 0.88 + self.beat_confidence * 0.38 + mid * 0.22,
            self.action_mix * 0.88 + self.master_impact * 0.54 + crest * self.spectral_flux * 0.46,
        ];
        let mut target_mode = 0usize;
        for mode in 1..scores.len() {
            if scores[mode] > scores[target_mode] {
                target_mode = mode;
            }
        }
        if self.director_hold > 0 {
            self.director_hold -= 1;
        } else if target_mode as u8 != self.director_mode
            && scores[target_mode] > scores[self.director_mode as usize] + 0.08
        {
            self.director_mode = target_mode as u8;
            self.director_hold = 24;
            self.director_transition = 1.0;
        }
        self.director_transition *= 0.92;

        let directional_target = match self.director_mode {
            0 => 0.5,
            1 => (audio[12] * treble_x + (1.0 - audio[12]) * mid_x).clamp(0.0, 1.0),
            2 => (mid_x * 0.62 + treble_x * 0.23 + bass_x * 0.15).clamp(0.0, 1.0),
            _ => (bass_x * 0.50 + mid_x * 0.30 + self.tracked_x * 0.20).clamp(0.0, 1.0),
        };
        self.foreground_velocity =
            self.foreground_velocity * 0.76 + (directional_target - self.foreground_x) * 0.24;
        self.foreground_x =
            (self.foreground_x + self.foreground_velocity.clamp(-0.09, 0.09)).clamp(0.0, 1.0);

        let quiet_target = ((1.0 - audio[0] * 2.8).clamp(0.0, 1.0)
            * (0.25 + self.dialogue_mix * 0.55 + self.anticipation * 0.45))
            .clamp(0.0, 0.78);
        self.cinematic_hush = self.cinematic_hush * 0.91 + quiet_target * 0.09;
        self.contrast_reserve = (self.contrast_reserve * 0.975
            + (quiet_target * 0.72 + self.anticipation * 0.35) * 0.025)
            .clamp(0.0, 0.82);

        let sequence_trigger = self.event_cooldown == 15
            && (self.director_mode == 3 || crest > 0.54)
            && self.event_energy > 0.24;
        if sequence_trigger {
            self.impact_sequence_phase = 0.0;
            self.impact_sequence_energy =
                (self.event_energy * 0.72 + self.contrast_reserve * 0.42).clamp(0.0, 1.0);
            self.contrast_reserve *= 0.25;
        }
        self.impact_sequence_phase =
            (self.impact_sequence_phase + 0.026 + self.impact_sequence_energy * 0.012).min(1.0);
        self.impact_sequence_energy *= 0.972;
        self.score_sweep =
            (self.score_sweep + 0.006 + self.beat_confidence * 0.010 + self.music_mix * 0.008)
                % 1.0;

        let sequence_phase = self.impact_sequence_phase;
        let ignition = (1.0 - sequence_phase * 9.0).clamp(0.0, 1.0) * self.impact_sequence_energy;
        let front_radius = sequence_phase * 1.12;
        let side_return = (1.0 - (sequence_phase - 0.44).abs() * 4.2).clamp(0.0, 1.0)
            * self.impact_sequence_energy;
        let rear_return = (1.0 - (sequence_phase - 0.72).abs() * 4.8).clamp(0.0, 1.0)
            * self.impact_sequence_energy;
        let score_angle = self.score_sweep * std::f32::consts::TAU;

        for (cell, color) in grid.iter_mut().enumerate() {
            let x = (cell % GRID_X) as f32 / (GRID_X - 1) as f32;
            let y = (cell / GRID_X) as f32 / (GRID_Y - 1) as f32;
            let edge = ((x - 0.5).abs() * 2.0).powf(1.6);
            let rear = y.powf(1.8);
            let foreground_distance = ((x - self.foreground_x).powi(2) + (y - 0.28).powi(2)).sqrt();
            let foreground = (1.0 - foreground_distance * 3.8).clamp(0.0, 1.0);
            let center_distance = ((x - 0.5).powi(2) + (y - 0.12).powi(2)).sqrt();
            let dialogue_focus =
                (1.0 - center_distance * 4.4).clamp(0.0, 1.0) * self.dialogue_mix * coherence;
            let room_envelopment = edge * (0.28 + rear * 0.72) * self.ambience_mix * audio[12];
            let score_ribbon_a =
                (score_angle + x * std::f32::consts::TAU * 1.4 - y * 2.6).sin() * 0.5 + 0.5;
            let score_ribbon_b =
                (score_angle * -0.82 + x * std::f32::consts::TAU * 1.1 + y * 3.0).sin() * 0.5 + 0.5;
            let score_field = (score_ribbon_a.powf(3.0) * mid * 0.58
                + score_ribbon_b.powf(4.0) * treble * 0.42)
                * self.music_mix;
            let impact_distance = ((x - self.foreground_x).powi(2) + (y - 0.72).powi(2)).sqrt();
            let impact_front = (1.0 - (impact_distance - front_radius).abs() * 7.0).clamp(0.0, 1.0)
                * self.impact_sequence_energy;
            let side_wave = side_return * edge * (0.35 + rear * 0.65);
            let rear_wave = rear_return * rear * (1.0 - (x - 0.5).abs() * 0.55);
            let hush_shape =
                self.cinematic_hush * (0.08 + edge * 0.14 + rear * 0.06) * (1.0 - ignition * 0.9);
            let base_gain = (1.0 - hush_shape).clamp(0.72, 1.0);

            for channel in 0..3 {
                let voice_color = if channel == 2 {
                    0.54
                } else if channel == 1 {
                    0.42
                } else {
                    0.22
                };
                let clean_impact = if channel == 0 {
                    0.86
                } else if channel == 1 {
                    0.62
                } else {
                    0.74
                };
                let foreground_color =
                    self.palette_primary[channel] * 0.58 + self.palette_accent[channel] * 0.42;
                let mode_light = match self.director_mode {
                    0 => dialogue_focus * voice_color * 0.34,
                    1 => room_envelopment * self.palette_accent[channel] * 0.26,
                    2 => score_field * foreground_color * 0.27,
                    _ => foreground * crest * foreground_color * 0.30,
                };
                color[channel] = (color[channel] * base_gain
                    + mode_light
                    + foreground * self.director_transition * foreground_color * 0.12
                    + ignition * clean_impact * 0.68
                    + impact_front * foreground_color * 0.44
                    + side_wave * self.palette_accent[channel] * 0.32
                    + rear_wave * self.afterglow_color[channel] * 0.28
                    + bass * rear * if channel == 0 { 0.055 } else { 0.004 })
                .clamp(0.0, 1.0);
            }
        }
    }
}

fn usage() {
    println!(
        "ScreenFX - native screen-reactive Alienware keyboard RGB\n\
         \n\
         Usage: screenfx.exe [options]\n\
         \n\
         Options:\n\
           --fps N            Lighting updates per second (default: 20)\n\
           --lighting-fps N   Adaptive keyboard writes per second (default: 20, max: 36)\n\
           --brightness N     Brightness from 0.0 to 2.0 (default: 0.95)\n\
           --saturation N     Saturation from 0.0 to 2.0 (default: 1.45)\n\
           --smoothing N      Previous-color weight, 0.0 to 0.95 (default: 0.42)\n\
           --cinema-x         Enable experimental spatial cinema master\n\
           --cinema-x2        Enable deep-room immersion and true dynamic range\n\
           --cinema-x3        Enable tracked objects and choreographed reflections\n\
           --cinema-x4        Enable temporal buildup, climax, and release direction\n\
           --cinema-x5        Enable persistent multi-object virtual theater\n\
           --cinema-x6        Enable time-of-flight auditorium wave field\n\
           --cinema-x7        Enable cinematic-intent and stereo-spectrum direction\n\
           --no-audio         Disable system-audio impact response\n\
           --preview          Capture and print colors without changing lighting\n\
           --help             Show this help"
    );
}

fn parse_args() -> Result<Config, String> {
    let mut config = Config {
        fps: 20,
        lighting_fps: 20,
        brightness: 0.95,
        saturation: 1.45,
        smoothing: 0.42,
        preview: false,
        audio: true,
        cinema_x: false,
        cinema_x2: false,
        cinema_x3: false,
        cinema_x4: false,
        cinema_x5: false,
        cinema_x6: false,
        cinema_x7: false,
    };
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = |args: &mut std::iter::Skip<std::env::Args>, name: &str| {
            args.next().ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--fps" => {
                config.fps = value(&mut args, "--fps")?
                    .parse()
                    .map_err(|_| "invalid fps")?
            }
            "--lighting-fps" => {
                config.lighting_fps = value(&mut args, "--lighting-fps")?
                    .parse()
                    .map_err(|_| "invalid lighting fps")?
            }
            "--brightness" => {
                config.brightness = value(&mut args, "--brightness")?
                    .parse()
                    .map_err(|_| "invalid brightness")?
            }
            "--saturation" => {
                config.saturation = value(&mut args, "--saturation")?
                    .parse()
                    .map_err(|_| "invalid saturation")?
            }
            "--smoothing" => {
                config.smoothing = value(&mut args, "--smoothing")?
                    .parse()
                    .map_err(|_| "invalid smoothing")?
            }
            "--preview" => config.preview = true,
            "--cinema-x" => config.cinema_x = true,
            "--cinema-x2" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
            }
            "--cinema-x3" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
                config.cinema_x3 = true;
            }
            "--cinema-x4" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
                config.cinema_x3 = true;
                config.cinema_x4 = true;
            }
            "--cinema-x5" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
                config.cinema_x3 = true;
                config.cinema_x4 = true;
                config.cinema_x5 = true;
            }
            "--cinema-x6" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
                config.cinema_x3 = true;
                config.cinema_x4 = true;
                config.cinema_x5 = true;
                config.cinema_x6 = true;
            }
            "--cinema-x7" => {
                config.cinema_x = true;
                config.cinema_x2 = true;
                config.cinema_x3 = true;
                config.cinema_x4 = true;
                config.cinema_x5 = true;
                config.cinema_x6 = true;
                config.cinema_x7 = true;
            }
            "--no-audio" => config.audio = false,
            "--help" | "-h" => {
                usage();
                std::process::exit(0);
            }
            _ => return Err(format!("unknown option: {arg}")),
        }
    }
    config.fps = config.fps.clamp(1, 60);
    config.lighting_fps = config.lighting_fps.clamp(1, 36);
    config.brightness = config.brightness.clamp(0.0, 2.0);
    config.saturation = config.saturation.clamp(0.0, 2.0);
    config.smoothing = config.smoothing.clamp(0.0, 0.95);
    Ok(config)
}

fn ambient_grid(frame: &[u8], width: usize, height: usize, config: &Config) -> [[f32; 3]; CELLS] {
    let pitch = frame.len() / height;
    let step_x = (width / 96).max(1);
    let step_y = (height / 54).max(1);
    let mut bins = [[0.0f64; 4]; CELLS];
    let mut full_frame_bins = [[0.0f64; 4]; CELLS];
    let mut column_ambient = [[0.0f64; 4]; GRID_X];
    for y in (0..height).step_by(step_y) {
        for x in (0..width).step_by(step_x) {
            let i = y * pitch + x * 4;
            let b = frame[i] as f64 / 255.0;
            let g = frame[i + 1] as f64 / 255.0;
            let r = frame[i + 2] as f64 / 255.0;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let chroma = max - min;
            let saturation = if max > 0.001 { chroma / max } else { 0.0 };
            let weight = 0.15 + saturation.powf(1.3) * 1.8 + max * 0.4;
            let cell_x = (x * GRID_X / width).min(GRID_X - 1);
            let normalized_y = y as f64 / height as f64;
            let global_weight = weight * (0.10 + max * chroma * 0.30);
            column_ambient[cell_x][0] += r * global_weight;
            column_ambient[cell_x][1] += g * global_weight;
            column_ambient[cell_x][2] += b * global_weight;
            column_ambient[cell_x][3] += global_weight;

            // Keep a restrained full-frame layer so explosions, flashes, and
            // moving objects anywhere on screen can steer the cinema director.
            let full_cell_y = (y * GRID_Y / height).min(GRID_Y - 1);
            let full_cell = full_cell_y * GRID_X + cell_x;
            let full_weight = weight * (0.28 + max * 0.24);
            full_frame_bins[full_cell][0] += r * full_weight;
            full_frame_bins[full_cell][1] += g * full_weight;
            full_frame_bins[full_cell][2] += b * full_weight;
            full_frame_bins[full_cell][3] += full_weight;

            // Project the lower 58% of the display downward onto the keyboard.
            if normalized_y >= 0.42 {
                let projected = ((normalized_y - 0.42) / 0.58).clamp(0.0, 0.999);
                let cell_y = (projected * GRID_Y as f64) as usize;
                let cell = cell_y * GRID_X + cell_x;
                let edge_weight = weight * (0.65 + projected.powf(2.0) * 1.75);
                bins[cell][0] += r * edge_weight;
                bins[cell][1] += g * edge_weight;
                bins[cell][2] += b * edge_weight;
                bins[cell][3] += edge_weight;
            }
        }
    }
    let mut result = [[0.0f32; 3]; CELLS];
    for cell in 0..CELLS {
        let column = cell % GRID_X;
        let ambient = if column_ambient[column][3] > 0.0 {
            [
                (column_ambient[column][0] / column_ambient[column][3]) as f32,
                (column_ambient[column][1] / column_ambient[column][3]) as f32,
                (column_ambient[column][2] / column_ambient[column][3]) as f32,
            ]
        } else {
            [0.0; 3]
        };
        let full_frame = if full_frame_bins[cell][3] > 0.0 {
            [
                (full_frame_bins[cell][0] / full_frame_bins[cell][3]) as f32,
                (full_frame_bins[cell][1] / full_frame_bins[cell][3]) as f32,
                (full_frame_bins[cell][2] / full_frame_bins[cell][3]) as f32,
            ]
        } else {
            ambient
        };
        if bins[cell][3] > 0.0 {
            for channel in 0..3 {
                let edge = (bins[cell][channel] / bins[cell][3]) as f32;
                result[cell][channel] =
                    edge * 0.72 + full_frame[channel] * 0.18 + ambient[channel] * 0.10;
            }
        } else {
            for channel in 0..3 {
                result[cell][channel] = full_frame[channel] * 0.72 + ambient[channel] * 0.28;
            }
        }
        let gray = result[cell][0] * 0.2126 + result[cell][1] * 0.7152 + result[cell][2] * 0.0722;
        for channel in &mut result[cell] {
            *channel = (gray + (*channel - gray) * config.saturation) * config.brightness;
            *channel = channel.clamp(0.0, 1.0).powf(0.82);
        }
    }
    result
}

fn smooth(
    previous: &mut [[f32; 3]; CELLS],
    next: [[f32; 3]; CELLS],
    amount: f32,
    lift_dark: bool,
) -> [[u8; 3]; CELLS] {
    let mut result = [[0u8; 3]; CELLS];
    for zone in 0..CELLS {
        for channel in 0..3 {
            previous[zone][channel] =
                previous[zone][channel] * amount + next[zone][channel] * (1.0 - amount);
            result[zone][channel] = (previous[zone][channel] * 255.0) as u8;
        }
        let peak = result[zone].iter().copied().max().unwrap_or(0);
        if lift_dark && peak < 48 {
            let lift = 48 - peak;
            result[zone][0] = result[zone][0].saturating_add(lift / 4);
            result[zone][1] = result[zone][1].saturating_add(lift / 2);
            result[zone][2] = result[zone][2].saturating_add(lift);
        }
    }
    result
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _instance_lock = ensure_single_instance()?;
    let config = parse_args().map_err(|e| format!("{e}\nRun with --help for usage."))?;
    let display = Display::primary()?;
    let width = display.width();
    let height = display.height();
    let mut capturer = Capturer::new(display)?;
    let frame_time = Duration::from_micros(1_000_000 / config.fps);
    let lighting_time = Duration::from_micros(1_000_000 / config.lighting_fps);
    let mut last_lighting = Instant::now() - lighting_time;
    let mut previous = [[0.0f32; 3]; CELLS];
    let mut cinematic = CinematicState::new();
    let mut _audio_process = None;
    let audio_level = if config.audio {
        if let Some((child, level)) = start_audio_meter() {
            _audio_process = Some(child);
            println!("Audio impact response: enabled.");
            Some(level)
        } else {
            eprintln!("Audio impact response unavailable; continuing with scene intensity.");
            None
        }
    } else {
        None
    };
    let mut bridge = if config.preview {
        println!("Preview mode: lighting will not be changed.");
        None
    } else {
        Some(DirectBridge::connect()?)
    };
    if config.cinema_x7 {
        println!(
            "Cinema X7 intent director: stereo-spectrum placement / cinematic modes / contrast reserve."
        );
    } else if config.cinema_x6 {
        println!("Cinema X6 auditorium: time-of-flight pressure / wavefronts / boundary returns.");
    } else if config.cinema_x5 {
        println!(
            "Cinema X5 virtual theater: multi-object field / wall reflections / spatial memory."
        );
    } else if config.cinema_x4 {
        println!("Cinema X4 temporal director: anticipation / climax / release / afterglow.");
    } else if config.cinema_x3 {
        println!("Cinema X3 object master: tracking / spectral events / staged reflections.");
    } else if config.cinema_x2 {
        println!("Cinema X2 immersion master: projection / fly-bys / deep room / dynamic range.");
    } else if config.cinema_x {
        println!("Cinema X spatial master: front / center / surround / height / LFE.");
    }
    println!("Cinema fusion director: dialogue / ambience / music / action.");
    println!(
        "ScreenFX: capturing {width}x{height} at {} FPS; keyboard at {} FPS. Press Ctrl+C to stop.",
        config.fps, config.lighting_fps
    );

    loop {
        let started = Instant::now();
        match capturer.frame() {
            Ok(frame) => {
                let mut grid = ambient_grid(&frame, width, height, &config);
                let audio = audio_level
                    .as_ref()
                    .map(|level| {
                        [
                            f32::from_bits(level.peak.load(Ordering::Relaxed)),
                            f32::from_bits(level.left.load(Ordering::Relaxed)),
                            f32::from_bits(level.right.load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[0].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[1].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[2].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[3].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[4].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[5].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[6].load(Ordering::Relaxed)),
                            f32::from_bits(level.bands[7].load(Ordering::Relaxed)),
                            f32::from_bits(level.center.load(Ordering::Relaxed)),
                            f32::from_bits(level.side.load(Ordering::Relaxed)),
                            f32::from_bits(level.directional[0].load(Ordering::Relaxed)),
                            f32::from_bits(level.directional[1].load(Ordering::Relaxed)),
                            f32::from_bits(level.directional[2].load(Ordering::Relaxed)),
                            f32::from_bits(level.coherence.load(Ordering::Relaxed)),
                            f32::from_bits(level.crest.load(Ordering::Relaxed)),
                        ]
                    })
                    .unwrap_or([0.0; AUDIO_VALUES]);
                cinematic.mix(
                    &mut grid,
                    audio,
                    config.cinema_x,
                    config.cinema_x2,
                    config.cinema_x3,
                    config.cinema_x4,
                    config.cinema_x5,
                    config.cinema_x6,
                    config.cinema_x7,
                );
                let reactive_smoothing =
                    (config.smoothing - cinematic.impact * 0.22).clamp(0.08, 0.95);
                let colors = smooth(&mut previous, grid, reactive_smoothing, !config.cinema_x2);
                if let Some(ref mut bridge) = bridge {
                    if last_lighting.elapsed() >= lighting_time {
                        bridge.set_colors(&colors)?;
                        last_lighting = Instant::now();
                    }
                } else {
                    print!(
                        "\rZones {}",
                        colors
                            .iter()
                            .map(|c| format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }
            }
            Err(error) if error.kind() == WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        thread::sleep(frame_time.saturating_sub(started.elapsed()));
    }
}
