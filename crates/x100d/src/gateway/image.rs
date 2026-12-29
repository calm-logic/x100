use x100_core::id::ProjectId;
use x100_orch::READ_IMAGE_MAX;
use x100_proto::{ErrorCode, RpcError, UploadImagePart};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Image {
    pub project: ProjectId,
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Arriving(Option<(Image, u64)>);

impl Arriving {
    pub(crate) fn take(&mut self, part: UploadImagePart) -> Result<Option<Image>, RpcError> {
        let held = self.0.take();
        if part.size > READ_IMAGE_MAX {
            return Err(RpcError::new(
                ErrorCode::TooLarge,
                format!("an image is at most {READ_IMAGE_MAX} bytes"),
            ));
        }
        let (mut image, size) = match held {
            _ if part.offset == 0 => {
                let image = Image {
                    project: part.project,
                    name: part.name,
                    bytes: Vec::new(),
                };
                (image, part.size)
            }
            Some((image, size))
                if image.project == part.project
                    && image.name == part.name
                    && size == part.size
                    && image.bytes.len() as u64 == part.offset =>
            {
                (image, size)
            }
            _ => {
                return Err(RpcError::new(
                    ErrorCode::WrongState,
                    "this part does not follow the one before it: send the image again from its start",
                ));
            }
        };
        image.bytes.extend_from_slice(&part.data.0);
        let arrived = image.bytes.len() as u64;
        if arrived > size {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "the parts hold more bytes than the image's size",
            ));
        }
        if arrived == size {
            return Ok(Some(image));
        }
        self.0 = Some((image, size));
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use x100_proto::Bytes;

    use super::*;

    fn part(offset: u64, data: &[u8]) -> UploadImagePart {
        UploadImagePart {
            project: ProjectId::from_u128(1),
            name: "photo.jpg".into(),
            size: 6,
            offset,
            data: Bytes(data.to_vec()),
        }
    }

    fn code(taken: Result<Option<Image>, RpcError>) -> ErrorCode {
        taken.unwrap_err().code
    }

    #[test]
    fn parts_in_order_make_the_image_and_leave_nothing_held() {
        let mut arriving = Arriving::default();
        assert_eq!(arriving.take(part(0, b"abc")), Ok(None));
        let image = arriving.take(part(3, b"def")).unwrap().unwrap();
        assert_eq!(image.bytes, b"abcdef");
        assert_eq!(image.name, "photo.jpg");
        assert_eq!(code(arriving.take(part(3, b"def"))), ErrorCode::WrongState);
    }

    #[test]
    fn a_part_out_of_place_or_of_another_image_is_refused_and_the_start_works_again() {
        let mut arriving = Arriving::default();
        for wrong in [
            part(2, b"def"),
            part(4, b"ef"),
            UploadImagePart {
                name: "other.jpg".into(),
                ..part(3, b"def")
            },
            UploadImagePart {
                project: ProjectId::from_u128(2),
                ..part(3, b"def")
            },
            UploadImagePart {
                size: 7,
                ..part(3, b"def")
            },
        ] {
            assert_eq!(arriving.take(part(0, b"abc")), Ok(None));
            assert_eq!(code(arriving.take(wrong)), ErrorCode::WrongState);
        }
        assert_eq!(arriving.take(part(0, b"abc")), Ok(None));
        assert_eq!(arriving.take(part(0, b"xyz")), Ok(None));
        let image = arriving.take(part(3, b"def")).unwrap().unwrap();
        assert_eq!(image.bytes, b"xyzdef");
    }

    #[test]
    fn no_more_is_held_than_an_agent_can_read_or_than_was_said() {
        let mut arriving = Arriving::default();
        let huge = UploadImagePart {
            size: READ_IMAGE_MAX + 1,
            ..part(0, b"abc")
        };
        assert_eq!(code(arriving.take(huge)), ErrorCode::TooLarge);
        assert_eq!(
            code(arriving.take(part(0, b"abcdefg"))),
            ErrorCode::InvalidParams
        );
        assert_eq!(code(arriving.take(part(3, b"def"))), ErrorCode::WrongState);
    }
}
