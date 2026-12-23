//! Other CAD programs' own files, read through [cadmpeg](https://github.com/cadmpeg/cadmpeg)
//! (Apache-2.0, pure Rust): FreeCAD `.FCStd`, Rhino `.3dm`, SolidWorks `.sldprt`, Inventor
//! `.ipt`, Fusion `.f3d`, CATIA `.CATPart`, NX and Creo `.prt` and ACIS `.sat`. cadmpeg decodes
//! the file into its neutral model and writes that as STEP, which the Import feature then reads
//! and keeps like any STEP file.
//!
//! The program's owner asked for as many formats as can be read, so cadmpeg's codecs for closed
//! formats are built too. How far they get differs from file to file; what is lost is reported
//! as warnings, and nothing here drives or needs another CAD program.
//!
//! NX and SolidWorks parts hold their bodies as Parasolid streams. Those are read by our own
//! Parasolid reader: first for NX, and for SolidWorks when cadmpeg finds no geometry.
//!
//! cadmpeg is not in the browser build, for its size: there only the Parasolid streams are read.

use std::io::Read;

/// File extensions read through cadmpeg (lower case).
pub const NATIVE_CAD_EXTS: [&str; 9] = ["fcstd", "3dm", "sldprt", "prt", "ipt", "f3d", "catpart", "sat", "sab"];

/// Is this a file name of one of those (any case)? Creo numbers its versions: `part.prt.3`.
pub fn is_native_cad_path(path: &str) -> bool {
    let path = unversioned(path);
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| NATIVE_CAD_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// `part.prt.3` without its version number.
fn unversioned(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && head.to_ascii_lowercase().ends_with(".prt") => head,
        _ => path,
    }
}

/// Restate another program's CAD file (`file` is its name) as STEP text, with the losses
/// and warnings cadmpeg reported. Panics inside cadmpeg become errors.
pub fn native_cad_to_step(bytes: &[u8], file: &str) -> Result<(String, Vec<String>), String> {
    let name = std::path::Path::new(unversioned(file)).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if ext == "prt"
        && let Some(r) = embedded_parasolid(bytes)
    {
        return Ok(r);
    }
    #[cfg(target_arch = "wasm32")]
    return embedded_parasolid(bytes).ok_or_else(|| {
        format!("{name}: this file opens in the PC version of DraftNew; here, ask for a STEP (.step) or Parasolid (.x_t) export of it")
    });
    #[cfg(not(target_arch = "wasm32"))]
    by_cadmpeg(bytes, &name, &ext)
}

#[cfg(not(target_arch = "wasm32"))]
fn by_cadmpeg(bytes: &[u8], name: &str, ext: &str) -> Result<(String, Vec<String>), String> {
    let r =
        solidcraft_kernel::guard("cadmpeg import", || convert::to_step(name, bytes).map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| {
            match e {
                solidcraft_kernel::KernelError::Invalid(m) => m,
                e => e.to_string(),
            }
        });
    match r {
        Err(e) if ext == "sldprt" => embedded_parasolid(bytes).ok_or(e),
        r => r,
    }
}

/// Most compressed streams tried, and bytes unpacked in all, looking for Parasolid ones.
const MAX_STREAMS: usize = 20_000;
const MAX_UNPACKED: usize = 512 << 20;

/// The Parasolid bodies kept inside a part file, plain or zlib-packed, as STEP. NX keeps each
/// body in a stream of its own.
fn embedded_parasolid(bytes: &[u8]) -> Option<(String, Vec<String>)> {
    const START: &[u8] = b"PS\0\0\0";
    // A stream of changes (deltas) means nothing without the rest.
    let whole = |s: &[u8]| s.starts_with(START) && !s.get(..200.min(s.len())).is_some_and(|h| h.windows(8).any(|w| w == b"(deltas)"));
    let mut found: Vec<Vec<u8>> = Vec::new();
    let (mut tried, mut unpacked) = (0usize, 0usize);
    for (i, w) in bytes.windows(5).enumerate() {
        if w == START {
            if let Some(s) = bytes.get(i..).filter(|s| whole(s)) {
                found.push(s.to_vec());
            }
        } else if w.first() == Some(&0x78) && matches!(w.get(1), Some(0x01 | 0x5e | 0x9c | 0xda)) {
            tried += 1;
            if tried > MAX_STREAMS || unpacked > MAX_UNPACKED {
                break;
            }
            let Some(rest) = bytes.get(i..) else { break };
            let mut out = Vec::new();
            let mut z = flate2::read::ZlibDecoder::new(rest);
            // Enough to know the stream by, then the rest of it.
            let _ = z.by_ref().take(256).read_to_end(&mut out);
            if whole(&out) {
                let _ = z.take((MAX_UNPACKED - unpacked.min(MAX_UNPACKED)) as u64).read_to_end(&mut out);
                unpacked += out.len();
                found.push(out);
            }
        }
        if found.len() > 256 {
            break;
        }
    }
    let streams: Vec<&[u8]> = found.iter().map(Vec::as_slice).collect();
    if streams.is_empty() { None } else { solidcraft_kernel::xt_streams_to_step(&streams).ok() }
}

#[cfg(not(target_arch = "wasm32"))]
mod convert {
    use std::io::Cursor;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeMode, DecodePolicy, ResourceLimits, View};
    use cadmpeg_ir::codec::write::{EncodeInput, target::TargetRequest};
    use cadmpeg_ir::codec::{DecodeFailure, DecodeOptions, DecodeResult};
    use cadmpeg_ir::validate::validate_neutral_for_decode;
    use cadmpeg_registry::{DETECTION_PREFIX_LEN, Format, InputCatalog, ResolveSourceError, ResolvedSource, build_encoder, forced_input};

    /// The codecs we accept (cadmpeg codec ids), whatever else the registry recognises.
    const ACCEPTED: [&str; 9] = ["fcstd", "rhino", "sldprt", "nx", "creo", "inventor", "f3d", "catia", "sat"];

    /// Caps for hostile input: cadmpeg's tight `service` profile, with our STEP size limit.
    pub(super) fn policy() -> DecodePolicy {
        DecodePolicy {
            mode: DecodeMode::Salvage,
            limits: ResourceLimits { max_input_bytes: crate::MAX_STEP_BYTES as u64, ..ResourceLimits::service() },
        }
    }

    /// Decode `bytes` (a file called `name`, extension `ext`) with the codec cadmpeg detects from
    /// the bytes, else the one the extension names, if it is one of `accepted`. Returns the codec id
    /// and the decoded model.
    pub(super) fn decode(name: &str, ext: &str, bytes: &[u8], accepted: &[&str]) -> Result<(String, DecodeResult), String> {
        let policy = policy();
        let catalog = InputCatalog::with_builtins();
        let codec = {
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).map_err(|e| e.to_string())?;
            let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(bytes);
            let resolved = catalog.resolve_seekable_source(&ctx, View::over_retained(prefix), &mut Cursor::new(bytes), None);
            let resolved = match resolved {
                Ok(ResolvedSource::Unrecognized | ResolvedSource::Cadir) | Err(ResolveSourceError::Ambiguous(_)) => {
                    match forced_input(ext).map_err(|e| e.to_string())? {
                        Some(forced) => catalog.resolve_source(&ctx, View::over_retained(prefix), Some(forced)),
                        None => Ok(ResolvedSource::Unrecognized),
                    }
                }
                other => other,
            };
            ctx.finish_session().map_err(|e| e.to_string())?;
            match resolved.map_err(|e| format!("{name}: {e}"))? {
                ResolvedSource::Native { codec, .. } => codec,
                _ => return Err(format!("{name}: unrecognised file contents")),
            }
        };
        let format = codec.id().as_str().to_string();
        if !accepted.contains(&format.as_str()) {
            return Err(format!("{name}: {format} files are not supported here"));
        }

        // Decode in memory under the caps.
        let options = DecodeOptions { policy, ..Default::default() };
        let decoded = codec.decode(&mut Cursor::new(bytes), &options).map_err(|e| match e {
            DecodeFailure::Codec(e) => format!("{name}: could not read this {format} file: {e}"),
            other => format!("{name}: {other}"),
        })?;
        Ok((format, decoded))
    }

    pub(super) fn to_step(name: &str, bytes: &[u8]) -> Result<(String, Vec<String>), String> {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if !super::NATIVE_CAD_EXTS.contains(&ext.as_str()) {
            return Err(format!("{name}: not supported here"));
        }
        let (format, decoded) = decode(name, &ext, bytes, &ACCEPTED)?;
        let policy = policy();
        let (ir, report, fidelity) = decoded.into_parts();
        if !report.geometry_transferred() {
            return Err(format!("{name}: no geometry could be read from this {format} file"));
        }
        let mut warnings: Vec<String> = report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();

        // Validate the neutral model, as cadmpeg's own conversion does.
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, bytes.len() as u64).map_err(|e| e.to_string())?;
        let validation = validate_neutral_for_decode(&ctx, &ir, Vec::new()).map_err(|e| e.to_string())?;
        ctx.finish_session().map_err(|e| e.to_string())?;
        warnings.extend(validation.findings.iter().map(|f| format!("{}: {}", f.severity, f.message)));
        if !validation.is_ok() {
            return Err(format!("{name}: the {format} model is invalid ({} errors)", validation.error_count()));
        }

        // Write it as STEP AP214.
        let plan = build_encoder(Format::Step)
            .plan(EncodeInput::new(&ir, Some(&fidelity)), TargetRequest::Explicit("ap214"))
            .map_err(|e| format!("{name}: could not restate as STEP: {e}"))?;
        let losses = &plan.report().losses;
        if losses.iter().any(|l| l.code.to_string() == "step/export.no-exportable-solids") {
            return Err(format!("{name}: this {format} file has no solids that can be imported"));
        }
        warnings.extend(losses.iter().map(|l| format!("{}: {}", l.code, l.message)));
        let mut out = Vec::new();
        plan.write_to(&mut out).map_err(|e| e.to_string())?;
        let step = String::from_utf8(out).map_err(|e| e.to_string())?;
        Ok((super::name_unnamed_products(step, name), warnings))
    }
}

/// cadmpeg's STEP writer calls a product it has no name for `cadmpeg_model`; name it after the
/// file instead (as plain STEP text: letters, digits, spaces, `-`, `_` and `.` only).
#[cfg(not(target_arch = "wasm32"))]
fn name_unnamed_products(step: String, file: &str) -> String {
    const PLACEHOLDER: &str = "'cadmpeg_model'";
    let stem: String = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')).collect())
        .unwrap_or_default();
    if stem.trim().is_empty() || !step.contains(PLACEHOLDER) { step } else { step.replace(PLACEHOLDER, &format!("'{stem}'")) }
}

#[cfg(test)]
mod tests;
