use super::{err, private_dir, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use uuid::Uuid;

const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_IMAGES: usize = 4;

#[derive(Deserialize)]
pub(super) struct Upload {
    name: String,
    data: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Image {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) mime_type: String,
}

pub(super) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub(super) fn store(run: &Path, uploads: Vec<Upload>) -> Result<Vec<Image>> {
    if uploads.is_empty() {
        return Ok(Vec::new());
    }
    if uploads.len() > MAX_IMAGES {
        return Err("Attach up to four images per message.".into());
    }
    let folder = run.join("images");
    private_dir(&folder)?;
    let mut saved = Vec::new();
    let outcome = (|| {
        for upload in uploads {
            if upload.data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
                return Err("Each attached image must be 5 MB or smaller.".into());
            }
            let bytes = STANDARD
                .decode(upload.data)
                .map_err(|_| "Could not decode the image.")?;
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err("Each attached image must be 5 MB or smaller.".into());
            }
            let mime_type = image_type(&bytes).ok_or("Attach a PNG, JPEG, or WebP image.")?;
            let image = Image {
                id: Uuid::new_v4(),
                name: upload
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(160)
                    .collect(),
                mime_type: mime_type.into(),
            };
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(folder.join(image.id.to_string()))
                .map_err(err)?;
            saved.push(image);
            file.write_all(&bytes).map_err(err)?;
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        remove(run, &saved);
        return Err(error);
    }
    Ok(saved)
}

pub(super) fn remove(run: &Path, images: &[Image]) {
    for image in images {
        let _ = fs::remove_file(run.join("images").join(image.id.to_string()));
    }
}

pub(super) fn preview(run: &Path, id: Uuid) -> Result<String> {
    let bytes = fs::read(run.join("images").join(id.to_string())).map_err(err)?;
    let mime_type = image_type(&bytes).ok_or("The saved attachment is not an image.")?;
    Ok(format!(
        "data:{mime_type};base64,{}",
        STANDARD.encode(bytes)
    ))
}
