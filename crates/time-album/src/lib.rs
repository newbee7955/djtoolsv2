//! Offline core domain logic for Time Album (时光相册): SQLite WAL store,
//! EXIF/GPS/Orientation decoder, AWS SigV4 S3/OSS/COS/MinIO/R2 client, perceptual
//! fingerprints & duplicate clustering, InsightFace SCRFD + ArcFace ONNX pipeline,
//! and embedded offline place-name reverse geocoding.

pub mod db;
pub mod exif;
pub mod face;
pub mod fingerprint;
pub mod geo;
pub mod mock_s3;
pub mod query;
pub mod s3;
pub mod semantic;
pub mod video;

#[cfg(test)]
mod tests;

pub use db::{AlbumDb, PhotoMetaRow};
