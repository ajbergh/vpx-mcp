//! Phase 06: evidence intake and planar photo registration.
//!
//! One stdin JSON request carries the source records, the landmarks with their
//! raw pixel positions, the landmarks with known VPU positions and the ball
//! reference used for scale. The command fits one planar homography, reports
//! per-landmark residuals, detects a swapped landmark, a wrong scale and an
//! ambiguous switch, and returns an actionable measurement request for every
//! critical unknown instead of filling it silently. Sources are only read.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const MAX_CLI_INPUT_BYTES: usize = 1024 * 1024;
const MAX_SOURCES: usize = 256;
const MAX_LANDMARKS: usize = 512;
/// Calibrated planar landmarks must stay within two VPU at the 95th percentile.
pub const TOLERANCE_VPU: f64 = 2.0;
/// A declared ball is 1-1/16 inch: 50 VPU across.
pub const BALL_DIAMETER_VPU: f64 = 50.0;
pub const BALL_DIAMETER_INCHES: f64 = 1.0625;
const SCALE_RELATIVE_LIMIT: f64 = 0.15;
const LOW_CONFIDENCE: f64 = 0.6;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    #[serde(default)]
    pub sources: Vec<Source>,
    pub landmarks: Vec<Landmark>,
    /// Ball diameter measured in the same photograph, in raw pixels.
    pub ball_diameter_pixels: f64,
    /// Declared uncertainty of the traced pixels.
    #[serde(default)]
    pub uncertainty_pixels: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    /// `photo`, `manual_page`, `bom` or `video_frame`.
    pub kind: String,
    pub sha256: String,
    /// Optional local copy to verify the digest against.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub crop: Option<[f64; 4]>,
    #[serde(default)]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    pub id: String,
    /// `fit`, `held_out` or `switch`.
    pub role: String,
    /// Traced position in raw photo pixels.
    pub pixel: [f64; 2],
    /// Known VPU position, when the landmark is already measured.
    #[serde(default)]
    pub known_vpu: Option<[f64; 2]>,
    #[serde(default)]
    pub confidence: f64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    /// `registered` or `needs_evidence`.
    pub status: &'static str,
    pub registration: Option<Registration>,
    pub scale: Option<Scale>,
    pub issues: Vec<Issue>,
    pub measurement_requests: Vec<MeasurementRequest>,
    pub sources: Vec<SourceSummary>,
    pub note: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Registration {
    pub fit_landmarks: usize,
    pub held_out_landmarks: usize,
    pub homography: [f64; 9],
    pub residuals: Vec<Residual>,
    pub residual_p95_vpu: f64,
    pub residual_max_vpu: f64,
    pub within_tolerance: bool,
}

#[derive(Debug, Serialize)]
pub struct Residual {
    pub id: String,
    pub role: String,
    pub error_vpu: f64,
}

#[derive(Debug, Serialize)]
pub struct Scale {
    pub ball_diameter_pixels: f64,
    pub ball_vpu_per_inch: f64,
    pub implied_vpu_per_pixel: f64,
    pub ball_vpu_per_pixel: f64,
    pub relative_difference: f64,
    pub consistent: bool,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub landmark: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MeasurementRequest {
    pub id: &'static str,
    pub target: String,
    pub reason: String,
    pub asked: String,
}

#[derive(Debug, Serialize)]
pub struct SourceSummary {
    pub id: String,
    pub kind: String,
    pub digest_matches: Option<bool>,
    pub confidence: Option<f64>,
    pub provenance_complete: bool,
}

/// One planar homography mapping raw pixels to VPU, with `h33 = 1`.
#[derive(Debug, Clone, Copy)]
pub struct Homography([f64; 9]);

impl Homography {
    pub fn coefficients(&self) -> [f64; 9] {
        self.0
    }

    pub fn apply(&self, point: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, e, f, g, h, _] = self.0;
        let w = g * point[0] + h * point[1] + 1.0;
        if !w.is_finite() || w.abs() < 1e-12 {
            return [f64::NAN, f64::NAN];
        }
        [
            (a * point[0] + b * point[1] + c) / w,
            (d * point[0] + e * point[1] + f) / w,
        ]
    }

    /// Fits a homography by least squares over at least four correspondences.
    pub fn fit(pairs: &[([f64; 2], [f64; 2])]) -> Result<Self> {
        if pairs.len() < 4 {
            bail!("a planar fit needs at least four correspondences");
        }
        let mut normal = [[0f64; 8]; 8];
        let mut rhs = [0f64; 8];
        for (pixel, vpu) in pairs {
            let (x, y) = (pixel[0], pixel[1]);
            let (u, v) = (vpu[0], vpu[1]);
            let rows = [
                ([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u),
                ([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v),
            ];
            for (row, target) in rows {
                for i in 0..8 {
                    for j in 0..8 {
                        normal[i][j] += row[i] * row[j];
                    }
                    rhs[i] += row[i] * target;
                }
            }
        }
        let solution = solve(normal, rhs)?;
        Ok(Homography([
            solution[0],
            solution[1],
            solution[2],
            solution[3],
            solution[4],
            solution[5],
            solution[6],
            solution[7],
            1.0,
        ]))
    }
}

fn solve(mut matrix: [[f64; 8]; 8], mut rhs: [f64; 8]) -> Result<[f64; 8]> {
    for column in 0..8 {
        let mut pivot = column;
        for row in column + 1..8 {
            if matrix[row][column].abs() > matrix[pivot][column].abs() {
                pivot = row;
            }
        }
        if matrix[pivot][column].abs() < 1e-12 {
            bail!("the correspondences are degenerate and cannot be fitted");
        }
        matrix.swap(column, pivot);
        rhs.swap(column, pivot);
        let divisor = matrix[column][column];
        for cell in matrix[column].iter_mut() {
            *cell /= divisor;
        }
        rhs[column] /= divisor;
        for row in 0..8 {
            if row == column {
                continue;
            }
            let factor = matrix[row][column];
            if factor == 0.0 {
                continue;
            }
            for cell in 0..8 {
                matrix[row][cell] -= factor * matrix[column][cell];
            }
            rhs[row] -= factor * rhs[column];
        }
    }
    Ok(rhs)
}

fn percentile(values: &[f64], fraction: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate(request: &Request) -> Result<()> {
    if request.schema_version != 1 {
        bail!("schema_version must be 1");
    }
    if request.sources.len() > MAX_SOURCES {
        bail!("sources exceed the {MAX_SOURCES}-entry limit");
    }
    if request.landmarks.len() > MAX_LANDMARKS {
        bail!("landmarks exceed the {MAX_LANDMARKS}-entry limit");
    }
    if !(request.ball_diameter_pixels > 0.0) || !request.ball_diameter_pixels.is_finite() {
        bail!("ball_diameter_pixels must be a positive measurement");
    }
    if !(0.0..=50.0).contains(&request.uncertainty_pixels) {
        bail!("uncertainty_pixels must be between 0 and 50");
    }
    for landmark in &request.landmarks {
        if landmark.id.trim().is_empty() || landmark.id.len() > 128 {
            bail!("landmark ids must contain 1 to 128 characters");
        }
        if !matches!(landmark.role.as_str(), "fit" | "held_out" | "switch") {
            bail!("unsupported landmark role '{}'", landmark.role);
        }
        if !(0.0..=1.0).contains(&landmark.confidence) {
            bail!("landmark confidence must be between 0 and 1");
        }
        if landmark.role != "switch" && landmark.known_vpu.is_none() {
            bail!(
                "landmark '{}' needs a known VPU position for its role",
                landmark.id
            );
        }
        if landmark.pixel.iter().any(|value| !value.is_finite()) {
            bail!("landmark '{}' has a non-finite pixel position", landmark.id);
        }
    }
    Ok(())
}

fn residual(error_vpu: [f64; 2]) -> f64 {
    (error_vpu[0] * error_vpu[0] + error_vpu[1] * error_vpu[1]).sqrt()
}

fn push_issue(
    issues: &mut Vec<Issue>,
    requests: &mut Vec<MeasurementRequest>,
    code: &'static str,
    message: String,
    landmark: Option<String>,
    id: &'static str,
    target: String,
    asked: &str,
) {
    let reason = message.clone();
    issues.push(Issue {
        code,
        message,
        landmark: landmark.clone(),
    });
    requests.push(MeasurementRequest {
        id,
        target: landmark.unwrap_or(target),
        reason,
        asked: asked.to_owned(),
    });
}

/// Evaluates one evidence request. Read-only.
pub fn evaluate(request: &Request) -> Result<Report> {
    validate(request)?;
    let mut issues = Vec::new();
    let mut requests = Vec::new();
    let sources: Vec<SourceSummary> = request
        .sources
        .iter()
        .map(|source| {
            let digest_matches = source.path.as_deref().map(|path| {
                fs::read(Path::new(path))
                    .is_ok_and(|bytes| crate::change_plan::sha(&bytes) == source.sha256)
            });
            if digest_matches == Some(false) {
                push_issue(
                    &mut issues,
                    &mut requests,
                    "source_digest_mismatch",
                    format!("source '{}' does not match its recorded digest", source.id),
                    None,
                    "rehash_source",
                    source.id.clone(),
                    "Re-export the source, hash the new original and record both digests.",
                );
            }
            SourceSummary {
                id: source.id.clone(),
                kind: source.kind.clone(),
                digest_matches,
                confidence: source.confidence,
                provenance_complete: is_sha256(&source.sha256)
                    && (source.page.is_some() || source.crop.is_some() || source.kind == "photo"),
            }
        })
        .collect();

    let fit_pairs: Vec<([f64; 2], [f64; 2])> = request
        .landmarks
        .iter()
        .filter(|landmark| landmark.role == "fit")
        .filter_map(|landmark| landmark.known_vpu.map(|vpu| (landmark.pixel, vpu)))
        .collect();
    let mut registration = None;
    let mut scale = None;
    if fit_pairs.len() < 4 {
        push_issue(
            &mut issues,
            &mut requests,
            "insufficient_correspondences",
            format!(
                "a planar fit needs four widely separated correspondences; found {}",
                fit_pairs.len()
            ),
            None,
            "add_correspondences",
            "playfield".into(),
            "Measure at least four widely separated non-collinear landmarks in one plane and record their pixel and VPU positions.",
        );
    } else if let Err(error) = Homography::fit(&fit_pairs) {
        push_issue(
            &mut issues,
            &mut requests,
            "degenerate_correspondences",
            error.to_string(),
            None,
            "reselect_correspondences",
            "playfield".into(),
            "Choose four widely separated non-collinear landmarks that are not duplicates.",
        );
    } else {
        let homography = Homography::fit(&fit_pairs)?;
        let outcome = register(request, &fit_pairs, &homography, &mut issues, &mut requests);
        registration = Some(outcome);
        scale = scale_report(request, &fit_pairs, &homography, &mut issues, &mut requests);
    }
    check_switches(request, &mut issues, &mut requests);
    let status = if issues.is_empty() {
        "registered"
    } else {
        "needs_evidence"
    };
    Ok(Report {
        schema_version: 1,
        status,
        registration,
        scale,
        issues,
        measurement_requests: requests,
        sources,
        note: "Registration is a planar fit over the supplied landmarks only. It does not verify the source photograph, the manual revision or any runtime behaviour.",
    })
}

fn register(
    request: &Request,
    fit_pairs: &[([f64; 2], [f64; 2])],
    homography: &Homography,
    issues: &mut Vec<Issue>,
    requests: &mut Vec<MeasurementRequest>,
) -> Registration {
    let mut residuals = Vec::new();
    for landmark in &request.landmarks {
        let Some(known) = landmark.known_vpu else {
            continue;
        };
        let mapped = homography.apply(landmark.pixel);
        residuals.push(Residual {
            id: landmark.id.clone(),
            role: landmark.role.clone(),
            error_vpu: residual([mapped[0] - known[0], mapped[1] - known[1]]),
        });
    }
    let errors: Vec<f64> = residuals.iter().map(|item| item.error_vpu).collect();
    let residual_p95_vpu = percentile(&errors, 0.95);
    let residual_max_vpu = errors.iter().copied().fold(0.0_f64, f64::max);
    let within_tolerance = residual_p95_vpu.is_finite()
        && residual_max_vpu.is_finite()
        && residual_p95_vpu <= TOLERANCE_VPU;
    for item in &residuals {
        if item.role == "held_out" && item.error_vpu > TOLERANCE_VPU {
            push_issue(
                issues,
                requests,
                "suspected_swapped_landmark",
                format!(
                    "held-out landmark '{}' is {:.2} VPU from its expected position",
                    item.id, item.error_vpu
                ),
                Some(item.id.clone()),
                "confirm_landmark",
                String::new(),
                "Confirm which physical feature this landmark is and re-measure it, or correct the recorded VPU position.",
            );
        }
    }
    // Leave-one-out refit exposes a swapped correspondence among the fitted
    // landmarks once there is redundancy beyond the minimum of four.
    if fit_pairs.len() >= 5 {
        let fitted: Vec<&Landmark> = request
            .landmarks
            .iter()
            .filter(|landmark| landmark.role == "fit" && landmark.known_vpu.is_some())
            .collect();
        for index in 0..fit_pairs.len() {
            let subset: Vec<_> = fit_pairs
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, pair)| *pair)
                .collect();
            let Ok(refit) = Homography::fit(&subset) else {
                continue;
            };
            let Some(landmark) = fitted.get(index) else {
                continue;
            };
            let expected = fit_pairs[index].1;
            let mapped = refit.apply(landmark.pixel);
            let error = residual([mapped[0] - expected[0], mapped[1] - expected[1]]);
            let reported = issues
                .iter()
                .any(|issue| issue.landmark.as_deref() == Some(landmark.id.as_str()));
            if error > TOLERANCE_VPU && !reported {
                push_issue(
                    issues,
                    requests,
                    "suspected_swapped_landmark",
                    format!(
                        "landmark '{}' disagrees with the rest of the fit by {error:.2} VPU",
                        landmark.id
                    ),
                    Some(landmark.id.clone()),
                    "confirm_landmark",
                    String::new(),
                    "Re-identify this landmark in the photo and correct either the pixel or the VPU position.",
                );
            }
        }
    }
    if !within_tolerance {
        push_issue(
            issues,
            requests,
            "registration_residual_out_of_tolerance",
            format!(
                "the 95th percentile residual is {residual_p95_vpu:.2} VPU; the tolerance is {TOLERANCE_VPU} VPU"
            ),
            None,
            "improve_registration",
            "playfield".into(),
            "Re-trace the landmarks with less lens distortion, a flatter view or additional measured constraints.",
        );
    }
    Registration {
        fit_landmarks: fit_pairs.len(),
        held_out_landmarks: residuals
            .iter()
            .filter(|item| item.role == "held_out")
            .count(),
        homography: homography.coefficients(),
        residuals,
        residual_p95_vpu,
        residual_max_vpu,
        within_tolerance,
    }
}

fn scale_report(
    request: &Request,
    fit_pairs: &[([f64; 2], [f64; 2])],
    homography: &Homography,
    issues: &mut Vec<Issue>,
    requests: &mut Vec<MeasurementRequest>,
) -> Option<Scale> {
    let count = fit_pairs.len() as f64;
    let centre = fit_pairs.iter().fold([0.0f64, 0.0f64], |acc, (pixel, _)| {
        [acc[0] + pixel[0] / count, acc[1] + pixel[1] / count]
    });
    let origin = homography.apply(centre);
    let step_x = homography.apply([centre[0] + 1.0, centre[1]]);
    let step_y = homography.apply([centre[0], centre[1] + 1.0]);
    if origin
        .iter()
        .chain(&step_x)
        .chain(&step_y)
        .any(|v| !v.is_finite())
    {
        push_issue(
            issues,
            requests,
            "degenerate_correspondences",
            "the fitted homography projects the playfield centroid near a projective horizon"
                .into(),
            None,
            "reselect_correspondences",
            "playfield".into(),
            "Choose four widely separated non-collinear landmarks in the same plane.",
        );
        return None;
    }
    let scale_x = residual([step_x[0] - origin[0], step_x[1] - origin[1]]);
    let scale_y = residual([step_y[0] - origin[0], step_y[1] - origin[1]]);
    let implied_vpu_per_pixel = (scale_x + scale_y) / 2.0;
    let ball_vpu_per_pixel = BALL_DIAMETER_VPU / request.ball_diameter_pixels;
    let relative_difference = if ball_vpu_per_pixel > 0.0 {
        (implied_vpu_per_pixel - ball_vpu_per_pixel).abs() / ball_vpu_per_pixel
    } else {
        0.0
    };
    let consistent = relative_difference <= SCALE_RELATIVE_LIMIT;
    if !consistent {
        push_issue(
            issues,
            requests,
            "scale_mismatch",
            format!(
                "the fitted scale implies {implied_vpu_per_pixel:.3} VPU per pixel while the ball reference implies {ball_vpu_per_pixel:.3} VPU per pixel ({:.0}% apart)",
                relative_difference * 100.0
            ),
            None,
            "remeasure_ball",
            "ball reference".into(),
            "Measure the ball diameter in the same plane and photo, or confirm the photograph is not distorted or cropped.",
        );
    }
    Some(Scale {
        ball_diameter_pixels: request.ball_diameter_pixels,
        ball_vpu_per_inch: BALL_DIAMETER_VPU / BALL_DIAMETER_INCHES,
        implied_vpu_per_pixel,
        ball_vpu_per_pixel,
        relative_difference,
        consistent,
    })
}

fn check_switches(
    request: &Request,
    issues: &mut Vec<Issue>,
    requests: &mut Vec<MeasurementRequest>,
) {
    let switches: Vec<&Landmark> = request
        .landmarks
        .iter()
        .filter(|landmark| landmark.role == "switch")
        .collect();
    for landmark in &switches {
        if landmark.confidence < LOW_CONFIDENCE {
            push_issue(
                issues,
                requests,
                "ambiguous_switch",
                format!(
                    "switch '{}' has confidence {:.2}, below the {LOW_CONFIDENCE} threshold",
                    landmark.id, landmark.confidence
                ),
                Some(landmark.id.clone()),
                "confirm_switch",
                String::new(),
                "Photograph the switch in a close-up or cite the manual page that identifies it before wiring it.",
            );
        }
    }
    for (index, first) in switches.iter().enumerate() {
        for second in switches.iter().skip(index + 1) {
            let distance = residual([
                first.pixel[0] - second.pixel[0],
                first.pixel[1] - second.pixel[1],
            ]);
            if distance < request.ball_diameter_pixels {
                push_issue(
                    issues,
                    requests,
                    "ambiguous_switch_pair",
                    format!(
                        "switches '{}' and '{}' are {distance:.1} px apart, less than one ball diameter",
                        first.id, second.id
                    ),
                    Some(second.id.clone()),
                    "separate_switches",
                    String::new(),
                    "Confirm both switch positions separately; a ball cannot distinguish points closer than its own diameter.",
                );
            }
        }
    }
}

enum CliFailure {
    InvalidInput(String),
    InputIo,
    OutputIo,
}

fn run_cli() -> std::result::Result<(), CliFailure> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((MAX_CLI_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| CliFailure::InputIo)?;
    if input.len() > MAX_CLI_INPUT_BYTES {
        return Err(CliFailure::InvalidInput(format!(
            "input exceeds the {MAX_CLI_INPUT_BYTES}-byte limit"
        )));
    }
    let request: Request = serde_json::from_slice(&input)
        .map_err(|error| CliFailure::InvalidInput(format!("invalid request JSON: {error}")))?;
    let report = evaluate(&request).map_err(|error| CliFailure::InvalidInput(error.to_string()))?;
    let output = serde_json::to_vec_pretty(&report).map_err(|_| CliFailure::OutputIo)?;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&output)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush())
        .map_err(|_| CliFailure::OutputIo)
}

/// Entry point for `--evidence-check`; the request arrives on stdin.
pub fn cli() -> u8 {
    match run_cli() {
        Ok(()) => 0,
        Err(CliFailure::InvalidInput(message)) => {
            eprintln!("VPX_EVIDENCE_INVALID_INPUT: {message}");
            2
        }
        Err(CliFailure::InputIo) => {
            eprintln!("VPX_EVIDENCE_INPUT_IO: unable to read stdin");
            3
        }
        Err(CliFailure::OutputIo) => {
            eprintln!("VPX_EVIDENCE_OUTPUT_IO: unable to write report to stdout");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pure_scale_translation_homography_is_recovered_exactly() {
        let pairs = [
            ([0.0, 0.0], [0.0, 0.0]),
            ([100.0, 0.0], [200.0, 0.0]),
            ([0.0, 100.0], [0.0, 200.0]),
            ([100.0, 100.0], [200.0, 200.0]),
        ];
        let homography = Homography::fit(&pairs).expect("fit");
        for (pixel, expected) in pairs {
            let mapped = homography.apply(pixel);
            assert!((mapped[0] - expected[0]).abs() < 1e-6);
            assert!((mapped[1] - expected[1]).abs() < 1e-6);
        }
        // A perspective term is recovered as well: five points generated from
        // a known homography are fitted back to it.
        let truth = Homography([1.1, 0.02, 3.0, 0.01, 1.05, 7.0, 0.0004, 0.0006, 1.0]);
        let pixels = [
            [0.0, 0.0],
            [400.0, 20.0],
            [10.0, 600.0],
            [420.0, 580.0],
            [210.0, 300.0],
        ];
        let pairs: Vec<_> = pixels
            .iter()
            .map(|pixel| (*pixel, truth.apply(*pixel)))
            .collect();
        let homography = Homography::fit(&pairs).expect("fit");
        for (pixel, expected) in &pairs {
            let mapped = homography.apply(*pixel);
            assert!(
                residual([mapped[0] - expected[0], mapped[1] - expected[1]]) < 1e-6,
                "{pixel:?} -> {mapped:?} expected {expected:?}"
            );
        }
    }

    #[test]
    fn degenerate_and_short_fits_are_refused() {
        assert!(Homography::fit(&[([0.0, 0.0], [0.0, 0.0]); 3]).is_err());
        let repeated = [([10.0, 10.0], [10.0, 10.0]); 4];
        assert!(Homography::fit(&repeated).is_err());
    }

    #[test]
    fn percentiles_and_validation_behave() {
        assert_eq!(percentile(&[], 0.95), 0.0);
        assert_eq!(percentile(&[1.0], 0.95), 1.0);
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 0.5), 3.0);
        assert!(is_sha256(&"a".repeat(64)));
        assert!(!is_sha256("A".repeat(64).as_str()));
        assert!(!is_sha256("abc"));
    }

    #[test]
    fn invalid_requests_are_refused() {
        let base = |landmarks: Vec<Landmark>| Request {
            schema_version: 1,
            sources: Vec::new(),
            landmarks,
            ball_diameter_pixels: 40.0,
            uncertainty_pixels: 1.0,
        };
        let mut request = base(Vec::new());
        request.schema_version = 2;
        assert!(validate(&request).is_err());
        let mut request = base(Vec::new());
        request.ball_diameter_pixels = 0.0;
        assert!(validate(&request).is_err());
        let request = base(vec![Landmark {
            id: "landmark.x".into(),
            role: "fit".into(),
            pixel: [0.0, 0.0],
            known_vpu: None,
            confidence: 1.0,
        }]);
        assert!(validate(&request).is_err());
        let request = base(vec![Landmark {
            id: "landmark.x".into(),
            role: "fit".into(),
            pixel: [0.0, 0.0],
            known_vpu: Some([0.0, 0.0]),
            confidence: 1.5,
        }]);
        assert!(validate(&request).is_err());
    }
}
