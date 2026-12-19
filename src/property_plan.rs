//! Typed preview only. No object mutation, no approval or publication path.
use crate::change_plan::{self, Fingerprint};
use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use vpin::vpx::{self, gameitem::GameItemEnum};

/// Explicit first-generation property allowlist. These are stored f32 values,
/// not effective runtime physics. Bounds are conservative tool policy, not
/// authoritative Visual Pinball engine limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    CenterX,
    CenterY,
    FlipperStrength,
    FlipperMass,
    FlipperElasticity,
    FlipperFriction,
    BumperForce,
    BumperRadius,
    BumperThreshold,
    LightIntensity,
    LightFadeSpeedUp,
    LightFadeSpeedDown,
    KickerRadius,
    KickerOrientation,
    KickerScatter,
    FlipperStartAngle,
    FlipperEndAngle,
    FlipperHeight,
    FlipperReturn,
    FlipperRampUp,
    BumperHeightScale,
    BumperOrientation,
    BumperRingSpeed,
    LightFalloffRadius,
    LightFalloffPower,
    LightTransmissionScale,
    LightDepthBias,
    LightMeshRadius,
    LightBulbHaloHeight,
    KickerHitAccuracy,
    PrimitiveRotationX,
    PrimitiveRotationY,
    PrimitiveRotationZ,
    PrimitiveTranslationX,
    PrimitiveTranslationY,
    PrimitiveTranslationZ,
    PrimitiveObjectRotationX,
    PrimitiveObjectRotationY,
    PrimitiveObjectRotationZ,
    PrimitiveElasticity,
    PrimitiveFriction,
    PrimitiveDepthBias,
    FlasherHeight,
    FlasherRotationX,
    FlasherRotationY,
    FlasherRotationZ,
    FlasherModulateVsAdd,
    FlasherDepthBias,
    FlasherPositionX,
    FlasherPositionY,
    PrimitivePositionX,
    PrimitivePositionY,
    PrimitivePositionZ,
    PrimitiveSizeX,
    PrimitiveSizeY,
    PrimitiveSizeZ,
    PlungerWidth,
    PlungerHeight,
    PlungerZAdjust,
    PlungerStroke,
    PlungerSpeedPull,
    PlungerSpeedFire,
    PlungerMechStrength,
    PlungerParkPosition,
    PlungerScatterVelocity,
    PlungerMomentumXfer,
    PlungerRodDiam,
    PlungerRingGap,
    PlungerRingDiam,
    PlungerRingWidth,
    PlungerSpringDiam,
    PlungerSpringGauge,
    PlungerSpringLoops,
    PlungerSpringEndLoops,
    SpinnerRotation,
    SpinnerHeight,
    SpinnerLength,
    SpinnerDamping,
    SpinnerElasticity,
    GateLength,
    GateHeight,
    GateRotation,
    GateElasticity,
    GateFriction,
    GateDamping,
    GateGravityFactor,
    WallThreshold,
    WallSlingshotForce,
    WallSlingshotThreshold,
    WallElasticity,
    WallElasticityFalloff,
    WallFriction,
    WallScatter,
    RampHeightBottom,
    RampHeightTop,
    RampWidthBottom,
    RampWidthTop,
    RampLeftWallHeight,
    RampRightWallHeight,
    RampLeftWallHeightVisible,
    RampRightWallHeightVisible,
    RampThreshold,
    RampElasticity,
    RampFriction,
    RampScatter,
    RampDepthBias,
    RubberHeight,
    RubberHitHeight,
    RubberElasticity,
    RubberElasticityFalloff,
    RubberFriction,
    RubberScatter,
    RubberRotationX,
    RubberRotationY,
    RubberRotationZ,
    TriggerHitHeight,
    HitTargetRotation,
    HitTargetThreshold,
    HitTargetElasticity,
    HitTargetElasticityFalloff,
    HitTargetFriction,
    HitTargetScatter,
    HitTargetDepthBias,
    HitTargetDropSpeed,
    HitTargetPositionX,
    HitTargetPositionY,
    HitTargetPositionZ,
    HitTargetSizeX,
    HitTargetSizeY,
    HitTargetSizeZ,
    DecalWidth,
    DecalHeight,
    DecalRotation,
    FlipperElasticityFalloff,
    FlipperScatter,
    FlipperTorqueDamping,
    FlipperTorqueDampingAngle,
    BumperScatter,
    BumperRingDropOffset,
    LightHeight,
    LightBulbModulateVsAdd,
    KickerHitHeight,
    PrimitiveThreshold,
    PrimitiveElasticityFalloff,
    PrimitiveScatter,
    PrimitiveCollisionReductionFactor,
    PrimitiveAlpha,
    PrimitiveReflectionStrength,
    PrimitiveRefractionThickness,
}

impl Property {
    const ALL: [Self; 149] = [
        Self::CenterX,
        Self::CenterY,
        Self::FlipperStrength,
        Self::FlipperMass,
        Self::FlipperElasticity,
        Self::FlipperFriction,
        Self::BumperForce,
        Self::BumperRadius,
        Self::BumperThreshold,
        Self::LightIntensity,
        Self::LightFadeSpeedUp,
        Self::LightFadeSpeedDown,
        Self::KickerRadius,
        Self::KickerOrientation,
        Self::KickerScatter,
        Self::FlipperStartAngle,
        Self::FlipperEndAngle,
        Self::FlipperHeight,
        Self::FlipperReturn,
        Self::FlipperRampUp,
        Self::BumperHeightScale,
        Self::BumperOrientation,
        Self::BumperRingSpeed,
        Self::LightFalloffRadius,
        Self::LightFalloffPower,
        Self::LightTransmissionScale,
        Self::LightDepthBias,
        Self::LightMeshRadius,
        Self::LightBulbHaloHeight,
        Self::KickerHitAccuracy,
        Self::PrimitiveRotationX,
        Self::PrimitiveRotationY,
        Self::PrimitiveRotationZ,
        Self::PrimitiveTranslationX,
        Self::PrimitiveTranslationY,
        Self::PrimitiveTranslationZ,
        Self::PrimitiveObjectRotationX,
        Self::PrimitiveObjectRotationY,
        Self::PrimitiveObjectRotationZ,
        Self::PrimitiveElasticity,
        Self::PrimitiveFriction,
        Self::PrimitiveDepthBias,
        Self::FlasherHeight,
        Self::FlasherRotationX,
        Self::FlasherRotationY,
        Self::FlasherRotationZ,
        Self::FlasherModulateVsAdd,
        Self::FlasherDepthBias,
        Self::FlasherPositionX,
        Self::FlasherPositionY,
        Self::PrimitivePositionX,
        Self::PrimitivePositionY,
        Self::PrimitivePositionZ,
        Self::PrimitiveSizeX,
        Self::PrimitiveSizeY,
        Self::PrimitiveSizeZ,
        Self::PlungerWidth,
        Self::PlungerHeight,
        Self::PlungerZAdjust,
        Self::PlungerStroke,
        Self::PlungerSpeedPull,
        Self::PlungerSpeedFire,
        Self::PlungerMechStrength,
        Self::PlungerParkPosition,
        Self::PlungerScatterVelocity,
        Self::PlungerMomentumXfer,
        Self::PlungerRodDiam,
        Self::PlungerRingGap,
        Self::PlungerRingDiam,
        Self::PlungerRingWidth,
        Self::PlungerSpringDiam,
        Self::PlungerSpringGauge,
        Self::PlungerSpringLoops,
        Self::PlungerSpringEndLoops,
        Self::SpinnerRotation,
        Self::SpinnerHeight,
        Self::SpinnerLength,
        Self::SpinnerDamping,
        Self::SpinnerElasticity,
        Self::GateLength,
        Self::GateHeight,
        Self::GateRotation,
        Self::GateElasticity,
        Self::GateFriction,
        Self::GateDamping,
        Self::GateGravityFactor,
        Self::WallThreshold,
        Self::WallSlingshotForce,
        Self::WallSlingshotThreshold,
        Self::WallElasticity,
        Self::WallElasticityFalloff,
        Self::WallFriction,
        Self::WallScatter,
        Self::RampHeightBottom,
        Self::RampHeightTop,
        Self::RampWidthBottom,
        Self::RampWidthTop,
        Self::RampLeftWallHeight,
        Self::RampRightWallHeight,
        Self::RampLeftWallHeightVisible,
        Self::RampRightWallHeightVisible,
        Self::RampThreshold,
        Self::RampElasticity,
        Self::RampFriction,
        Self::RampScatter,
        Self::RampDepthBias,
        Self::RubberHeight,
        Self::RubberHitHeight,
        Self::RubberElasticity,
        Self::RubberElasticityFalloff,
        Self::RubberFriction,
        Self::RubberScatter,
        Self::RubberRotationX,
        Self::RubberRotationY,
        Self::RubberRotationZ,
        Self::TriggerHitHeight,
        Self::HitTargetRotation,
        Self::HitTargetThreshold,
        Self::HitTargetElasticity,
        Self::HitTargetElasticityFalloff,
        Self::HitTargetFriction,
        Self::HitTargetScatter,
        Self::HitTargetDepthBias,
        Self::HitTargetDropSpeed,
        Self::HitTargetPositionX,
        Self::HitTargetPositionY,
        Self::HitTargetPositionZ,
        Self::HitTargetSizeX,
        Self::HitTargetSizeY,
        Self::HitTargetSizeZ,
        Self::DecalWidth,
        Self::DecalHeight,
        Self::DecalRotation,
        Self::FlipperElasticityFalloff,
        Self::FlipperScatter,
        Self::FlipperTorqueDamping,
        Self::FlipperTorqueDampingAngle,
        Self::BumperScatter,
        Self::BumperRingDropOffset,
        Self::LightHeight,
        Self::LightBulbModulateVsAdd,
        Self::KickerHitHeight,
        Self::PrimitiveThreshold,
        Self::PrimitiveElasticityFalloff,
        Self::PrimitiveScatter,
        Self::PrimitiveCollisionReductionFactor,
        Self::PrimitiveAlpha,
        Self::PrimitiveReflectionStrength,
        Self::PrimitiveRefractionThickness,
    ];
    pub(crate) fn bounds(self) -> (f32, f32) {
        match self {
            Self::CenterX | Self::CenterY => (-100000.0, 100000.0),
            Self::FlipperMass => (0.01, 100.0),
            Self::FlipperElasticity => (0.0, 2.0),
            Self::FlipperFriction => (0.0, 1.0),
            Self::BumperRadius | Self::KickerRadius => (0.1, 1000.0),
            Self::KickerOrientation => (-360.0, 360.0),
            Self::KickerScatter => (0.0, 360.0),
            Self::BumperThreshold => (0.0, 10000.0),
            Self::FlipperStartAngle => (-360.00, 360.00),
            Self::FlipperEndAngle => (-360.00, 360.00),
            Self::FlipperHeight => (0.00, 1000.00),
            Self::FlipperReturn => (0.00, 1.00),
            Self::FlipperRampUp => (0.00, 100000.00),
            Self::BumperHeightScale => (0.01, 1000.00),
            Self::BumperOrientation => (-360.00, 360.00),
            Self::BumperRingSpeed => (0.00, 10000.00),
            Self::LightFalloffRadius => (0.10, 10000.00),
            Self::LightFalloffPower => (0.00, 100.00),
            Self::LightTransmissionScale => (0.00, 100.00),
            Self::LightDepthBias => (-10000.00, 10000.00),
            Self::LightMeshRadius => (0.00, 1000.00),
            Self::LightBulbHaloHeight => (0.00, 10000.00),
            Self::KickerHitAccuracy => (0.00, 1.00),
            Self::PrimitiveRotationX => (-360.00, 360.00),
            Self::PrimitiveRotationY => (-360.00, 360.00),
            Self::PrimitiveRotationZ => (-360.00, 360.00),
            Self::PrimitiveTranslationX => (-100000.00, 100000.00),
            Self::PrimitiveTranslationY => (-100000.00, 100000.00),
            Self::PrimitiveTranslationZ => (-100000.00, 100000.00),
            Self::PrimitiveObjectRotationX => (-360.00, 360.00),
            Self::PrimitiveObjectRotationY => (-360.00, 360.00),
            Self::PrimitiveObjectRotationZ => (-360.00, 360.00),
            Self::PrimitiveElasticity => (0.00, 2.00),
            Self::PrimitiveFriction => (0.00, 1.00),
            Self::PrimitiveDepthBias => (-10000.00, 10000.00),
            Self::FlasherHeight => (-10000.00, 10000.00),
            Self::FlasherRotationX => (-360.00, 360.00),
            Self::FlasherRotationY => (-360.00, 360.00),
            Self::FlasherRotationZ => (-360.00, 360.00),
            Self::FlasherModulateVsAdd => (0.00, 1.00),
            Self::FlasherDepthBias => (-10000.00, 10000.00),
            Self::FlasherPositionX => (-100000.00, 100000.00),
            Self::FlasherPositionY => (-100000.00, 100000.00),
            Self::PrimitivePositionX => (-100000.00, 100000.00),
            Self::PrimitivePositionY => (-100000.00, 100000.00),
            Self::PrimitivePositionZ => (-100000.00, 100000.00),
            Self::PrimitiveSizeX => (0.01, 100000.00),
            Self::PrimitiveSizeY => (0.01, 100000.00),
            Self::PrimitiveSizeZ => (0.01, 100000.00),
            Self::PlungerWidth => (0.1, 1000.0),
            Self::PlungerHeight => (0.1, 1000.0),
            Self::PlungerZAdjust => (-1000.0, 1000.0),
            Self::PlungerStroke => (0.1, 1000.0),
            Self::PlungerSpeedPull => (0.0, 10000.0),
            Self::PlungerSpeedFire => (0.0, 10000.0),
            Self::PlungerMechStrength => (0.0, 10000.0),
            Self::PlungerParkPosition => (0.0, 1.0),
            Self::PlungerScatterVelocity => (0.0, 10000.0),
            Self::PlungerMomentumXfer => (0.0, 10.0),
            Self::PlungerRodDiam => (0.01, 1000.0),
            Self::PlungerRingGap => (0.0, 1000.0),
            Self::PlungerRingDiam => (0.01, 1000.0),
            Self::PlungerRingWidth => (0.01, 1000.0),
            Self::PlungerSpringDiam => (0.01, 1000.0),
            Self::PlungerSpringGauge => (0.01, 1000.0),
            Self::PlungerSpringLoops => (0.0, 100.0),
            Self::PlungerSpringEndLoops => (0.0, 100.0),
            Self::SpinnerRotation => (-360.0, 360.0),
            Self::SpinnerHeight => (0.0, 1000.0),
            Self::SpinnerLength => (0.1, 1000.0),
            Self::SpinnerDamping => (0.0, 1.0),
            Self::SpinnerElasticity => (0.0, 2.0),
            Self::GateLength => (0.1, 1000.0),
            Self::GateHeight => (0.0, 1000.0),
            Self::GateRotation => (-360.0, 360.0),
            Self::GateElasticity => (0.0, 2.0),
            Self::GateFriction => (0.0, 1.0),
            Self::GateDamping => (0.0, 1.0),
            Self::GateGravityFactor => (0.0, 10.0),
            Self::WallThreshold => (0.0, 10000.0),
            Self::WallSlingshotForce => (0.0, 10000.0),
            Self::WallSlingshotThreshold => (0.0, 10000.0),
            Self::WallElasticity => (0.0, 2.0),
            Self::WallElasticityFalloff => (0.0, 10.0),
            Self::WallFriction => (0.0, 1.0),
            Self::WallScatter => (-360.0, 360.0),
            Self::RampHeightBottom => (-1000.0, 10000.0),
            Self::RampHeightTop => (-1000.0, 10000.0),
            Self::RampWidthBottom => (1.0, 1000.0),
            Self::RampWidthTop => (1.0, 1000.0),
            Self::RampLeftWallHeight => (0.0, 1000.0),
            Self::RampRightWallHeight => (0.0, 1000.0),
            Self::RampLeftWallHeightVisible => (0.0, 1000.0),
            Self::RampRightWallHeightVisible => (0.0, 1000.0),
            Self::RampThreshold => (0.0, 10000.0),
            Self::RampElasticity => (0.0, 2.0),
            Self::RampFriction => (0.0, 1.0),
            Self::RampScatter => (-360.0, 360.0),
            Self::RampDepthBias => (-10000.0, 10000.0),
            Self::RubberHeight => (-1000.0, 10000.0),
            Self::RubberHitHeight => (-1000.0, 10000.0),
            Self::RubberElasticity => (0.0, 2.0),
            Self::RubberElasticityFalloff => (0.0, 10.0),
            Self::RubberFriction => (0.0, 1.0),
            Self::RubberScatter => (-360.0, 360.0),
            Self::RubberRotationX => (-360.0, 360.0),
            Self::RubberRotationY => (-360.0, 360.0),
            Self::RubberRotationZ => (-360.0, 360.0),
            Self::TriggerHitHeight => (1.0, 1000.0),
            Self::HitTargetRotation => (-360.0, 360.0),
            Self::HitTargetThreshold => (0.0, 10000.0),
            Self::HitTargetElasticity => (0.0, 2.0),
            Self::HitTargetElasticityFalloff => (0.0, 10.0),
            Self::HitTargetFriction => (0.0, 1.0),
            Self::HitTargetScatter => (-360.0, 360.0),
            Self::HitTargetDepthBias => (-10000.0, 10000.0),
            Self::HitTargetDropSpeed => (0.0, 10000.0),
            Self::HitTargetPositionX => (-100000.0, 100000.0),
            Self::HitTargetPositionY => (-100000.0, 100000.0),
            Self::HitTargetPositionZ => (-100000.0, 100000.0),
            Self::HitTargetSizeX => (0.01, 100000.0),
            Self::HitTargetSizeY => (0.01, 100000.0),
            Self::HitTargetSizeZ => (0.01, 100000.0),
            Self::DecalWidth => (0.1, 10000.0),
            Self::DecalHeight => (0.1, 10000.0),
            Self::DecalRotation => (-360.0, 360.0),
            Self::FlipperElasticityFalloff => (0.0, 10.0),
            Self::FlipperScatter => (-360.0, 360.0),
            Self::FlipperTorqueDamping => (0.0, 1.0),
            Self::FlipperTorqueDampingAngle => (0.0, 360.0),
            Self::BumperScatter => (-360.0, 360.0),
            Self::BumperRingDropOffset => (-1000.0, 1000.0),
            Self::LightHeight => (-1000.0, 10000.0),
            Self::LightBulbModulateVsAdd => (0.0, 1.0),
            Self::KickerHitHeight => (0.0, 1000.0),
            Self::PrimitiveThreshold => (0.0, 10000.0),
            Self::PrimitiveElasticityFalloff => (0.0, 10.0),
            Self::PrimitiveScatter => (-360.0, 360.0),
            Self::PrimitiveCollisionReductionFactor => (0.0, 1.0),
            Self::PrimitiveAlpha => (0.0, 1.0),
            Self::PrimitiveReflectionStrength => (0.0, 1.0),
            Self::PrimitiveRefractionThickness => (0.0, 1000.0),
            _ => (0.0, 100000.0),
        }
    }

    pub(crate) fn read(self, item: &GameItemEnum) -> Result<f32> {
        let value = match (self, item) {
            (Self::CenterX, GameItemEnum::Flipper(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Flipper(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Bumper(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Bumper(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Kicker(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Kicker(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Gate(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Gate(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Plunger(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Plunger(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Spinner(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Spinner(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Timer(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Timer(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Decal(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Decal(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Light(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Light(v)) => v.center.y,
            (Self::CenterX, GameItemEnum::Trigger(v)) => v.center.x,
            (Self::CenterY, GameItemEnum::Trigger(v)) => v.center.y,
            (Self::FlipperStrength, GameItemEnum::Flipper(v)) => v.strength,
            (Self::FlipperMass, GameItemEnum::Flipper(v)) => v.mass,
            (Self::FlipperElasticity, GameItemEnum::Flipper(v)) => v.elasticity,
            (Self::FlipperFriction, GameItemEnum::Flipper(v)) => v.friction,
            (Self::BumperForce, GameItemEnum::Bumper(v)) => v.force,
            (Self::BumperRadius, GameItemEnum::Bumper(v)) => v.radius,
            (Self::BumperThreshold, GameItemEnum::Bumper(v)) => v.threshold,
            (Self::LightIntensity, GameItemEnum::Light(v)) => v.intensity,
            (Self::LightFadeSpeedUp, GameItemEnum::Light(v)) => v.fade_speed_up,
            (Self::LightFadeSpeedDown, GameItemEnum::Light(v)) => v.fade_speed_down,
            (Self::KickerRadius, GameItemEnum::Kicker(v)) => v.radius,
            (Self::KickerOrientation, GameItemEnum::Kicker(v)) => v.orientation,
            (Self::KickerScatter, GameItemEnum::Kicker(v)) => v.scatter,
            (Self::FlipperStartAngle, GameItemEnum::Flipper(v)) => v.start_angle,
            (Self::FlipperEndAngle, GameItemEnum::Flipper(v)) => v.end_angle,
            (Self::FlipperHeight, GameItemEnum::Flipper(v)) => v.height,
            (Self::FlipperReturn, GameItemEnum::Flipper(v)) => v.return_,
            (Self::FlipperRampUp, GameItemEnum::Flipper(v)) => v.ramp_up,
            (Self::BumperHeightScale, GameItemEnum::Bumper(v)) => v.height_scale,
            (Self::BumperOrientation, GameItemEnum::Bumper(v)) => v.orientation,
            (Self::BumperRingSpeed, GameItemEnum::Bumper(v)) => v.ring_speed,
            (Self::LightFalloffRadius, GameItemEnum::Light(v)) => v.falloff_radius,
            (Self::LightFalloffPower, GameItemEnum::Light(v)) => v.falloff_power,
            (Self::LightTransmissionScale, GameItemEnum::Light(v)) => v.transmission_scale,
            (Self::LightDepthBias, GameItemEnum::Light(v)) => v.depth_bias,
            (Self::LightMeshRadius, GameItemEnum::Light(v)) => v.mesh_radius,
            (Self::LightBulbHaloHeight, GameItemEnum::Light(v)) => v.bulb_halo_height,
            (Self::KickerHitAccuracy, GameItemEnum::Kicker(v)) => v.hit_accuracy,
            (Self::PrimitiveRotationX, GameItemEnum::Primitive(v)) => v.rot_and_tra[0],
            (Self::PrimitiveRotationY, GameItemEnum::Primitive(v)) => v.rot_and_tra[1],
            (Self::PrimitiveRotationZ, GameItemEnum::Primitive(v)) => v.rot_and_tra[2],
            (Self::PrimitiveTranslationX, GameItemEnum::Primitive(v)) => v.rot_and_tra[3],
            (Self::PrimitiveTranslationY, GameItemEnum::Primitive(v)) => v.rot_and_tra[4],
            (Self::PrimitiveTranslationZ, GameItemEnum::Primitive(v)) => v.rot_and_tra[5],
            (Self::PrimitiveObjectRotationX, GameItemEnum::Primitive(v)) => v.rot_and_tra[6],
            (Self::PrimitiveObjectRotationY, GameItemEnum::Primitive(v)) => v.rot_and_tra[7],
            (Self::PrimitiveObjectRotationZ, GameItemEnum::Primitive(v)) => v.rot_and_tra[8],
            (Self::PrimitiveElasticity, GameItemEnum::Primitive(v)) => v.elasticity,
            (Self::PrimitiveFriction, GameItemEnum::Primitive(v)) => v.friction,
            (Self::PrimitiveDepthBias, GameItemEnum::Primitive(v)) => v.depth_bias,
            (Self::FlasherHeight, GameItemEnum::Flasher(v)) => v.height,
            (Self::FlasherRotationX, GameItemEnum::Flasher(v)) => v.rot_x,
            (Self::FlasherRotationY, GameItemEnum::Flasher(v)) => v.rot_y,
            (Self::FlasherRotationZ, GameItemEnum::Flasher(v)) => v.rot_z,
            (Self::FlasherModulateVsAdd, GameItemEnum::Flasher(v)) => v.modulate_vs_add,
            (Self::FlasherDepthBias, GameItemEnum::Flasher(v)) => v.depth_bias,
            (Self::FlasherPositionX, GameItemEnum::Flasher(v)) => {
                v.pos_x.context("Stored position absent")?
            }
            (Self::FlasherPositionY, GameItemEnum::Flasher(v)) => {
                v.pos_y.context("Stored position absent")?
            }
            (Self::PrimitivePositionX, GameItemEnum::Primitive(v)) => v.position.x,
            (Self::PrimitivePositionY, GameItemEnum::Primitive(v)) => v.position.y,
            (Self::PrimitivePositionZ, GameItemEnum::Primitive(v)) => v.position.z,
            (Self::PrimitiveSizeX, GameItemEnum::Primitive(v)) => v.size.x,
            (Self::PrimitiveSizeY, GameItemEnum::Primitive(v)) => v.size.y,
            (Self::PrimitiveSizeZ, GameItemEnum::Primitive(v)) => v.size.z,
            (Self::PlungerWidth, GameItemEnum::Plunger(v)) => v.width,
            (Self::PlungerHeight, GameItemEnum::Plunger(v)) => v.height,
            (Self::PlungerZAdjust, GameItemEnum::Plunger(v)) => v.z_adjust,
            (Self::PlungerStroke, GameItemEnum::Plunger(v)) => v.stroke,
            (Self::PlungerSpeedPull, GameItemEnum::Plunger(v)) => v.speed_pull,
            (Self::PlungerSpeedFire, GameItemEnum::Plunger(v)) => v.speed_fire,
            (Self::PlungerMechStrength, GameItemEnum::Plunger(v)) => v.mech_strength,
            (Self::PlungerParkPosition, GameItemEnum::Plunger(v)) => v.park_position,
            (Self::PlungerScatterVelocity, GameItemEnum::Plunger(v)) => v.scatter_velocity,
            (Self::PlungerMomentumXfer, GameItemEnum::Plunger(v)) => v.momentum_xfer,
            (Self::PlungerRodDiam, GameItemEnum::Plunger(v)) => v.rod_diam,
            (Self::PlungerRingGap, GameItemEnum::Plunger(v)) => v.ring_gap,
            (Self::PlungerRingDiam, GameItemEnum::Plunger(v)) => v.ring_diam,
            (Self::PlungerRingWidth, GameItemEnum::Plunger(v)) => v.ring_width,
            (Self::PlungerSpringDiam, GameItemEnum::Plunger(v)) => v.spring_diam,
            (Self::PlungerSpringGauge, GameItemEnum::Plunger(v)) => v.spring_gauge,
            (Self::PlungerSpringLoops, GameItemEnum::Plunger(v)) => v.spring_loops,
            (Self::PlungerSpringEndLoops, GameItemEnum::Plunger(v)) => v.spring_end_loops,
            (Self::SpinnerRotation, GameItemEnum::Spinner(v)) => v.rotation,
            (Self::SpinnerHeight, GameItemEnum::Spinner(v)) => v.height,
            (Self::SpinnerLength, GameItemEnum::Spinner(v)) => v.length,
            (Self::SpinnerDamping, GameItemEnum::Spinner(v)) => v.damping,
            (Self::SpinnerElasticity, GameItemEnum::Spinner(v)) => v.elasticity,
            (Self::GateLength, GameItemEnum::Gate(v)) => v.length,
            (Self::GateHeight, GameItemEnum::Gate(v)) => v.height,
            (Self::GateRotation, GameItemEnum::Gate(v)) => v.rotation,
            (Self::GateElasticity, GameItemEnum::Gate(v)) => v.elasticity,
            (Self::GateFriction, GameItemEnum::Gate(v)) => v.friction,
            (Self::GateDamping, GameItemEnum::Gate(v)) => {
                v.damping.context("Explicit stored value absent")?
            }
            (Self::GateGravityFactor, GameItemEnum::Gate(v)) => {
                v.gravity_factor.context("Explicit stored value absent")?
            }
            (Self::WallThreshold, GameItemEnum::Wall(v)) => v.threshold,
            (Self::WallSlingshotForce, GameItemEnum::Wall(v)) => v.slingshot_force,
            (Self::WallSlingshotThreshold, GameItemEnum::Wall(v)) => v.slingshot_threshold,
            (Self::WallElasticity, GameItemEnum::Wall(v)) => v.elasticity,
            (Self::WallElasticityFalloff, GameItemEnum::Wall(v)) => v
                .elasticity_falloff
                .context("Explicit stored value absent")?,
            (Self::WallFriction, GameItemEnum::Wall(v)) => v.friction,
            (Self::WallScatter, GameItemEnum::Wall(v)) => v.scatter,
            (Self::RampHeightBottom, GameItemEnum::Ramp(v)) => v.height_bottom,
            (Self::RampHeightTop, GameItemEnum::Ramp(v)) => v.height_top,
            (Self::RampWidthBottom, GameItemEnum::Ramp(v)) => v.width_bottom,
            (Self::RampWidthTop, GameItemEnum::Ramp(v)) => v.width_top,
            (Self::RampLeftWallHeight, GameItemEnum::Ramp(v)) => v.left_wall_height,
            (Self::RampRightWallHeight, GameItemEnum::Ramp(v)) => v.right_wall_height,
            (Self::RampLeftWallHeightVisible, GameItemEnum::Ramp(v)) => v.left_wall_height_visible,
            (Self::RampRightWallHeightVisible, GameItemEnum::Ramp(v)) => {
                v.right_wall_height_visible
            }
            (Self::RampThreshold, GameItemEnum::Ramp(v)) => {
                v.threshold.context("Explicit stored value absent")?
            }
            (Self::RampElasticity, GameItemEnum::Ramp(v)) => v.elasticity,
            (Self::RampFriction, GameItemEnum::Ramp(v)) => v.friction,
            (Self::RampScatter, GameItemEnum::Ramp(v)) => v.scatter,
            (Self::RampDepthBias, GameItemEnum::Ramp(v)) => v.depth_bias,
            (Self::RubberHeight, GameItemEnum::Rubber(v)) => v.height,
            (Self::RubberHitHeight, GameItemEnum::Rubber(v)) => {
                v.hit_height.context("Explicit stored value absent")?
            }
            (Self::RubberElasticity, GameItemEnum::Rubber(v)) => v.elasticity,
            (Self::RubberElasticityFalloff, GameItemEnum::Rubber(v)) => v.elasticity_falloff,
            (Self::RubberFriction, GameItemEnum::Rubber(v)) => v.friction,
            (Self::RubberScatter, GameItemEnum::Rubber(v)) => v.scatter,
            (Self::RubberRotationX, GameItemEnum::Rubber(v)) => v.rot_x,
            (Self::RubberRotationY, GameItemEnum::Rubber(v)) => v.rot_y,
            (Self::RubberRotationZ, GameItemEnum::Rubber(v)) => v.rot_z,
            (Self::TriggerHitHeight, GameItemEnum::Trigger(v)) => v.hit_height,
            (Self::HitTargetRotation, GameItemEnum::HitTarget(v)) => v.rot_z,
            (Self::HitTargetThreshold, GameItemEnum::HitTarget(v)) => v.threshold,
            (Self::HitTargetElasticity, GameItemEnum::HitTarget(v)) => v.elasticity,
            (Self::HitTargetElasticityFalloff, GameItemEnum::HitTarget(v)) => v.elasticity_falloff,
            (Self::HitTargetFriction, GameItemEnum::HitTarget(v)) => v.friction,
            (Self::HitTargetScatter, GameItemEnum::HitTarget(v)) => v.scatter,
            (Self::HitTargetDepthBias, GameItemEnum::HitTarget(v)) => v.depth_bias,
            (Self::HitTargetDropSpeed, GameItemEnum::HitTarget(v)) => v.drop_speed,
            (Self::HitTargetPositionX, GameItemEnum::HitTarget(v)) => v.position.x,
            (Self::HitTargetPositionY, GameItemEnum::HitTarget(v)) => v.position.y,
            (Self::HitTargetPositionZ, GameItemEnum::HitTarget(v)) => v.position.z,
            (Self::HitTargetSizeX, GameItemEnum::HitTarget(v)) => v.size.x,
            (Self::HitTargetSizeY, GameItemEnum::HitTarget(v)) => v.size.y,
            (Self::HitTargetSizeZ, GameItemEnum::HitTarget(v)) => v.size.z,
            (Self::DecalWidth, GameItemEnum::Decal(v)) => v.width,
            (Self::DecalHeight, GameItemEnum::Decal(v)) => v.height,
            (Self::DecalRotation, GameItemEnum::Decal(v)) => v.rotation,
            (Self::FlipperElasticityFalloff, GameItemEnum::Flipper(v)) => v.elasticity_falloff,
            (Self::FlipperScatter, GameItemEnum::Flipper(v)) => {
                v.scatter.context("Explicit stored value absent")?
            }
            (Self::FlipperTorqueDamping, GameItemEnum::Flipper(v)) => {
                v.torque_damping.context("Explicit stored value absent")?
            }
            (Self::FlipperTorqueDampingAngle, GameItemEnum::Flipper(v)) => {
                v.torque_damping_angle
                    .context("Explicit stored value absent")?
            }
            (Self::BumperScatter, GameItemEnum::Bumper(v)) => {
                v.scatter.context("Explicit stored value absent")?
            }
            (Self::BumperRingDropOffset, GameItemEnum::Bumper(v)) => {
                v.ring_drop_offset.context("Explicit stored value absent")?
            }
            (Self::LightHeight, GameItemEnum::Light(v)) => {
                v.height.context("Explicit stored value absent")?
            }
            (Self::LightBulbModulateVsAdd, GameItemEnum::Light(v)) => v.bulb_modulate_vs_add,
            (Self::KickerHitHeight, GameItemEnum::Kicker(v)) => {
                v.hit_height.context("Explicit stored value absent")?
            }
            (Self::PrimitiveThreshold, GameItemEnum::Primitive(v)) => v.threshold,
            (Self::PrimitiveElasticityFalloff, GameItemEnum::Primitive(v)) => v.elasticity_falloff,
            (Self::PrimitiveScatter, GameItemEnum::Primitive(v)) => v.scatter,
            (Self::PrimitiveCollisionReductionFactor, GameItemEnum::Primitive(v)) => v
                .collision_reduction_factor
                .context("Explicit stored value absent")?,
            (Self::PrimitiveAlpha, GameItemEnum::Primitive(v)) => {
                v.alpha.context("Explicit stored value absent")?
            }
            (Self::PrimitiveReflectionStrength, GameItemEnum::Primitive(v)) => v
                .reflection_strength
                .context("Explicit stored value absent")?,
            (Self::PrimitiveRefractionThickness, GameItemEnum::Primitive(v)) => v
                .refraction_thickness
                .context("Explicit stored value absent")?,
            _ => bail!("Property is not supported for this game-item type"),
        };
        if !value.is_finite() {
            bail!("Stored property is not finite");
        }
        Ok(value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub expected_source_sha256: String,
    /// Zero-based game-item index in this exact source revision.
    pub index: usize,
    /// Exact, case-sensitive stored object name as an additional identity check.
    pub expected_name: String,
    pub property: Property,
    /// Expected stored value, converted to f32 by JSON decoding.
    pub expected_value: f32,
    /// Proposed stored value; must be finite and within tool policy bounds.
    pub new_value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub plan_id: String,
    pub operation: String,
    pub source_path: String,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub item_type: String,
    pub property: Property,
    pub old_value: f32,
    pub new_value: f32,
    pub policy_min: f32,
    pub policy_max: f32,
    pub apply_enabled: bool,
}

fn validate(edit: &Edit) -> Result<()> {
    if edit.expected_source_sha256.len() != 64
        || !edit
            .expected_source_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        bail!("expected_source_sha256 must be a lowercase SHA-256");
    }
    if edit.expected_name.is_empty()
        || edit.expected_name.len() > 256
        || edit.expected_name.contains('\0')
    {
        bail!("Expected object name must contain 1–256 UTF-8 bytes without NUL");
    }
    let (min, max) = edit.property.bounds();
    if !edit.expected_value.is_finite()
        || !edit.new_value.is_finite()
        || !(min..=max).contains(&edit.new_value)
    {
        bail!(
            "Expected value must be finite and proposed value must be within tool policy bounds [{min}, {max}]"
        );
    }
    if edit.expected_value == edit.new_value {
        bail!("No-op property edit");
    }
    Ok(())
}

pub fn plan(path: &Path, relative: &str, edit: &Edit) -> Result<Plan> {
    validate(edit)?;
    let before = change_plan::fingerprint(path)?;
    if before.sha256 != edit.expected_source_sha256 {
        bail!("Source fingerprint mismatch; inspect again");
    }
    let mut file = vpx::open(path).context("Cannot open VPX for property planning")?;
    let data = file.read_gamedata()?;
    if data.locked.unwrap_or(0) & 1 != 0 {
        bail!("Table is editor-locked");
    }
    let items = file.read_gameitems()?;
    let item = items
        .get(edit.index)
        .context("Game item index out of range")?;
    if item.name() != edit.expected_name
        || items
            .iter()
            .filter(|i| i.name().eq_ignore_ascii_case(&edit.expected_name))
            .count()
            != 1
    {
        bail!("Stored item identity is ambiguous or differs from expected_name");
    }
    if item.is_locked() != Some(false) {
        bail!("Game item is editor-locked or lock state unavailable");
    }
    let old = edit.property.read(item)?;
    if old.to_bits() != edit.expected_value.to_bits() {
        bail!("Stored property differs from expected_value");
    }
    crate::apply_property::check_record(
        &crate::apply_property::read_item_at(path, edit.index)?,
        edit.property,
        old,
    )?;
    let (min, max) = edit.property.bounds();
    let mut plan = Plan {
        schema_version: 1,
        plan_id: String::new(),
        operation: "preview_object_property_replace".into(),
        source_path: relative.into(),
        source: before.clone(),
        index: edit.index,
        item_name: item.name().into(),
        item_type: item.type_name(),
        property: edit.property,
        old_value: old,
        new_value: edit.new_value,
        policy_min: min,
        policy_max: max,
        apply_enabled: false,
    };
    let mut digest_input = b"vpx-mcp-property-plan-v1\0".to_vec();
    digest_input.extend(serde_json::to_vec(&plan)?);
    plan.plan_id = change_plan::sha(&digest_input);
    if change_plan::fingerprint(path)? != before {
        bail!("Source changed during planning");
    }
    Ok(plan)
}

pub fn validate_plan(
    path: &Path,
    relative: &str,
    supplied: &Plan,
) -> Result<change_plan::PlanValidation> {
    if supplied.schema_version != 1
        || supplied.source_path != relative
        || supplied.operation != "preview_object_property_replace"
        || supplied.apply_enabled
    {
        bail!("Unsupported or mismatched property plan");
    }
    let regenerated = plan(
        path,
        relative,
        &Edit {
            expected_source_sha256: supplied.source.sha256.clone(),
            index: supplied.index,
            expected_name: supplied.item_name.clone(),
            property: supplied.property,
            expected_value: supplied.old_value,
            new_value: supplied.new_value,
        },
    )?;
    if &regenerated != supplied {
        bail!("Property plan differs from recomputed preview");
    }
    Ok(change_plan::PlanValidation {
        schema_version: 1,
        plan_id: regenerated.plan_id,
        status: "matches_current_source_preview_only".into(),
        source: regenerated.source,
        apply_enabled: false,
    })
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EditableField {
    pub property: Property,
    pub stored_value: f32,
    pub policy_min: f32,
    pub policy_max: f32,
    pub explicit_record_verified: bool,
    pub eligible_for_preview: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EditableFields {
    pub schema_version: u32,
    pub source: Fingerprint,
    pub index: usize,
    pub item_name: String,
    pub item_type: String,
    pub table_locked: bool,
    pub object_unlocked: bool,
    pub fields: Vec<EditableField>,
    /// Separate strict boolean/RGB allowlist; existing numeric fields remain unchanged.
    pub typed_fields: Vec<crate::typed_property::EditableField>,
}

/// Enumerate finite stored values, not a generic writable field dictionary.
/// Missing optional values are not synthesized; raw record eligibility is
/// checked separately from value presence.
pub fn editable_fields(path: &Path, index: usize) -> Result<EditableFields> {
    let source = change_plan::fingerprint(path)?;
    let mut f = vpx::open(path)?;
    let table_locked = f.read_gamedata()?.locked.unwrap_or(0) & 1 != 0;
    let items = f.read_gameitems()?;
    let item = items.get(index).context("Game item index out of range")?;
    let raw = crate::apply_property::read_item_at(path, index)?;
    let object_unlocked = item.is_locked() == Some(false);
    let identity_usable =
        !item.name().is_empty() && item.name().len() <= 256 && !item.name().contains('\0');
    let unique = items
        .iter()
        .filter(|i| i.name().eq_ignore_ascii_case(item.name()))
        .count()
        == 1;
    let mut fields = Vec::new();
    for property in Property::ALL {
        if let Ok(stored_value) = property.read(item) {
            let (policy_min, policy_max) = property.bounds();
            let explicit_record_verified =
                crate::apply_property::check_record(&raw, property, stored_value).is_ok();
            fields.push(EditableField {
                property,
                stored_value,
                policy_min,
                policy_max,
                explicit_record_verified,
                eligible_for_preview: explicit_record_verified
                    && !table_locked
                    && object_unlocked
                    && identity_usable
                    && unique,
            });
        }
    }
    let typed_fields = crate::typed_property::editable_fields(
        item,
        &raw,
        !table_locked && object_unlocked && identity_usable && unique,
    );
    if change_plan::fingerprint(path)? != source {
        bail!("Source changed during inspection");
    }
    let mut end = item.name().len().min(256);
    while !item.name().is_char_boundary(end) {
        end -= 1;
    }
    Ok(EditableFields {
        schema_version: 1,
        source,
        index,
        item_name: item.name()[..end].into(),
        item_type: item.type_name(),
        table_locked,
        object_unlocked,
        fields,
        typed_fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vpin::vpx::gameitem::flipper::Flipper;

    #[test]
    fn ambiguous_case_insensitive_identity_is_not_editable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        for name in ["LeftFlipper", "leftflipper"] {
            let mut f = Flipper::default();
            f.name = name.into();
            f.strength = 2200.0;
            f.is_locked = false;
            table.add_game_item(GameItemEnum::Flipper(f));
        }
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let fields = editable_fields(&path, 0)?;
        assert!(!fields.fields.is_empty());
        assert!(fields.fields.iter().all(|f| !f.eligible_for_preview));
        let e = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "LeftFlipper".into(),
            property: Property::FlipperStrength,
            expected_value: 2200.0,
            new_value: 2400.0,
        };
        assert!(plan(&path, "source.vpx", &e).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        Ok(())
    }
    #[test]
    fn typed_plan_checks_identity_range_staleness_and_preserves_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.vpx");
        vpx::new_minimal_vpx(&path)?;
        let mut table = vpx::read(&path)?;
        let mut flipper = Flipper::default();
        flipper.name = "LeftFlipper".into();
        flipper.strength = 2200.0;
        flipper.is_locked = false;
        table.add_game_item(GameItemEnum::Flipper(flipper));
        vpx::write(&path, &table)?;
        let before = change_plan::fingerprint(&path)?;
        let mut edit = Edit {
            expected_source_sha256: before.sha256.clone(),
            index: 0,
            expected_name: "LeftFlipper".into(),
            property: Property::FlipperStrength,
            expected_value: 2200.0,
            new_value: 2400.0,
        };
        let fields = editable_fields(&path, 0)?;
        // The default template has twelve explicit numeric fields; three
        // additional optional flipper fields are absent until stored.
        assert_eq!(fields.fields.len(), 12);
        assert!(
            fields
                .fields
                .iter()
                .any(|f| f.property == Property::CenterX)
        );
        assert!(
            fields
                .fields
                .iter()
                .any(|f| f.property == Property::CenterY)
        );
        assert!(fields.fields.iter().any(|f| f.property == Property::FlipperElasticityFalloff && f.eligible_for_preview));
        assert!(!fields.fields.iter().any(|f| matches!(
            f.property,
            Property::FlipperScatter
                | Property::FlipperTorqueDamping
                | Property::FlipperTorqueDampingAngle
        )));
        assert!(
            fields
                .typed_fields
                .iter()
                .any(|f| f.field == crate::typed_property::Field::FlipperVisible
                    && f.eligible_for_preview)
        );
        assert!(fields.fields.iter().all(|f| f.eligible_for_preview));
        let p = plan(&path, "source.vpx", &edit)?;
        assert_eq!(p.old_value, 2200.0);
        assert_eq!(p.new_value, 2400.0);
        assert!(!p.apply_enabled);
        let decoded: Plan = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert_eq!(
            validate_plan(&path, "source.vpx", &decoded)?.plan_id,
            p.plan_id
        );
        let mut bad = p.clone();
        bad.new_value = 2500.0;
        assert!(validate_plan(&path, "source.vpx", &bad).is_err());
        edit.expected_name = "RightFlipper".into();
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.expected_name = "LeftFlipper".into();
        edit.expected_value = 2100.0;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.expected_value = 2200.0;
        edit.property = Property::BumperForce;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.property = Property::FlipperStrength;
        edit.new_value = -1.0;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        edit.new_value = 2400.0;
        edit.index = 100;
        assert!(plan(&path, "source.vpx", &edit).is_err());
        assert_eq!(change_plan::fingerprint(&path)?, before);
        table.set_script("' changed".into());
        vpx::write(&path, &table)?;
        assert!(validate_plan(&path, "source.vpx", &p).is_err());
        Ok(())
    }

    #[test]
    fn finite_noop_and_bounds() {
        let mut edit = Edit {
            expected_source_sha256: "0".repeat(64),
            index: 0,
            expected_name: "Light1".into(),
            property: Property::LightIntensity,
            expected_value: 1.0,
            new_value: f32::NAN,
        };
        assert!(validate(&edit).is_err());
        edit.new_value = 1.0;
        assert!(validate(&edit).is_err());
        edit.new_value = 2.0;
        assert!(validate(&edit).is_ok());
    }
}
