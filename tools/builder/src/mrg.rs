//! Validation of a Gravity Defied `.mrg` track pack against what the game reads
//! (src/core/level.c, physics.c) and its fixed limits (save.h), so a bad file is
//! reported up front instead of producing a ROM that crashes or loses tracks.
//!
//! Layout (big-endian): for each of the 3 leagues, a u32 track count followed by
//! that many entries of { u32 offset of the track data, NUL-terminated name }.
//! Track data: 0x33, i32 start x/y, i32 finish x/y, u16 point count, i32 first
//! x/y, then per point either 0xFF + i32 x/y (absolute) or i8 dx, i8 dy.

/// Leagues in every pack (save.h NUM_LEAGUES); the file has no count header.
pub const NUM_LEAGUES: usize = 3;
/// Their engine classes, as the game labels them.
pub const LEAGUE_NAMES: [&str; NUM_LEAGUES] = ["100cc", "175cc", "220cc"];
/// Tracks across all leagues that progress can be saved for (save.h).
pub const MAX_TRACKS_TOTAL: usize = 1024;
/// Track points the physics keeps (physics.c MAXP); the rest of a longer track is cut off.
pub const MAX_POINTS: usize = 160;

pub struct Track {
    pub name: String,
    pub points: usize,
}

pub struct Pack {
    pub leagues: Vec<Vec<Track>>,
}

pub struct Report {
    pub pack: Option<Pack>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        let b = self.data.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }
    fn i32(&mut self) -> Option<i32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn cstr(&mut self) -> Option<Vec<u8>> {
        let end = self.data[self.pos..].iter().position(|&b| b == 0)?;
        let s = self.data[self.pos..self.pos + end].to_vec();
        self.pos += end + 1;
        Some(s)
    }
}

// raw level coordinate -> internal units, as convert_coord() in level.h
fn convert(raw: i32) -> i32 {
    (raw.wrapping_shl(16)) >> 3
}

/// Points the physics would keep (strictly increasing X, capped by the stream), or
/// an error if the track data is malformed / runs past the end of the file.
fn check_track(data: &[u8], offset: usize) -> Result<usize, String> {
    let mut r = Reader { data, pos: offset };
    match r.u8() {
        Some(0x33) => {}
        Some(b) => return Err(format!("track data starts with 0x{b:02X}, expected 0x33")),
        None => return Err("track offset points past the end of the file".into()),
    }
    for _ in 0..4 {
        r.i32().ok_or("track header is truncated")?;
    }
    let count = r.u16().ok_or("track header is truncated")? as usize;
    if count < 2 {
        return Err(format!("track has {count} point(s); at least 2 are needed"));
    }
    let mut x = convert(r.i32().ok_or("track points are truncated")?);
    r.i32().ok_or("track points are truncated")?;
    let mut kept = 1;
    let mut last_x = x;
    for _ in 1..count {
        let dx = r.u8().ok_or("track points run past the end of the file")? as i8;
        if dx == -1 {
            x = convert(r.i32().ok_or("track points run past the end of the file")?);
            r.i32().ok_or("track points run past the end of the file")?;
        } else {
            r.u8().ok_or("track points run past the end of the file")?;
            x = x.wrapping_add(convert(dx as i32));
        }
        if x > last_x {
            kept += 1;
            last_x = x;
        }
    }
    Ok(kept)
}

pub fn validate(data: &[u8]) -> Report {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut leagues = Vec::new();
    let mut r = Reader { data, pos: 0 };

    for l in 0..NUM_LEAGUES {
        let league_name = LEAGUE_NAMES[l];
        let Some(count) = r.i32() else {
            errors.push(format!("league {league_name}: file ends before its track list (a pack needs {NUM_LEAGUES} leagues)"));
            break;
        };
        if count <= 0 || count as usize > MAX_TRACKS_TOTAL {
            errors.push(format!("league {league_name}: implausible track count {count}"));
            break;
        }
        let mut tracks = Vec::new();
        for t in 0..count as usize {
            let (Some(offset), Some(name)) = (r.i32(), r.cstr()) else {
                errors.push(format!("league {league_name}: track list is truncated at track {}", t + 1));
                break;
            };
            let name_str = String::from_utf8_lossy(&name).into_owned();
            let label = format!("league {league_name}, track {} \"{name_str}\"", t + 1);
            if name.is_empty() {
                warnings.push(format!("league {league_name}, track {}: empty name", t + 1));
            }
            // The 5x7 font covers ASCII 32..95; lowercase is drawn as uppercase.
            if name.iter().any(|&c| !(32..=126).contains(&c) || matches!(c, b'`' | b'{' | b'|' | b'}' | b'~')) {
                warnings.push(format!("{label}: name has characters the in-game font can't draw"));
            }
            if name.len() > 17 {
                warnings.push(format!("{label}: name is {} chars; more than 17 can overlap the detail pane on GBA/PSP", name.len()));
            }
            let points = match check_track(data, offset.max(0) as usize) {
                Ok(p) => p,
                Err(e) => {
                    errors.push(format!("{label}: {e}"));
                    0
                }
            };
            if points > MAX_POINTS {
                warnings.push(format!("{label}: {points} track points; the game keeps the first {MAX_POINTS}, the rest is cut off"));
            }
            tracks.push(Track { name: name_str, points });
        }
        leagues.push(tracks);
        if !errors.is_empty() {
            break;
        }
    }

    let total: usize = leagues.iter().map(|l: &Vec<Track>| l.len()).sum();
    if total > MAX_TRACKS_TOTAL {
        errors.push(format!("{total} tracks in total; saves hold at most {MAX_TRACKS_TOTAL}"));
    }
    let pack = if errors.is_empty() { Some(Pack { leagues }) } else { None };
    Report { pack, errors, warnings }
}
