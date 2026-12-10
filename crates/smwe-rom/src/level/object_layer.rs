#![allow(dead_code)]

use std::convert::TryInto;

use nom::{
    bytes::complete::{tag, take},
    multi::many_till,
    IResult,
};

pub const NON_EXIT_INSTANCE_SIZE: usize = 3;
pub const EXIT_INSTANCE_SIZE: usize = 4;

pub type StandardObjectID = u8;
pub type ExtendedObjectID = u8;

#[derive(Debug, Clone)]
pub struct StandardObject([u8; NON_EXIT_INSTANCE_SIZE]);

#[derive(Debug, Clone)]
pub struct ExitObject([u8; EXIT_INSTANCE_SIZE]);

#[derive(Debug, Clone)]
pub struct ScreenJumpObject([u8; NON_EXIT_INSTANCE_SIZE]);

#[derive(Debug, Clone)]
pub struct ExtendedOtherObject([u8; NON_EXIT_INSTANCE_SIZE]);

#[derive(Debug, Clone)]
pub enum ExtendedInstance {
    Exit(ExitObject),
    ScreenJump(ScreenJumpObject),
    Other(ExtendedOtherObject),
}

#[derive(Debug, Clone)]
pub enum ObjectInstance {
    Standard(StandardObject),
    Extended(ExtendedInstance),
}

#[derive(Debug, Clone)]
pub struct ObjectLayer {
    _objects: Vec<ObjectInstance>,
    raw_bytes: Vec<u8>,
}

impl ExitObject {
    pub fn screen_number(&self) -> u8 {
        // ---ppppp -------- -------- --------
        // screen_number = ppppp
        self.0[0] & 0b11111
    }

    pub fn secondary_exit(&self) -> bool {
        // -------- ------s- -------- --------
        // secondary_exit = s
        (self.0[1] & 0b10) != 0
    }

    pub fn destination_level(&self) -> u16 {
        // -------- -------D -------- dddddddd
        // destination_level = Ddddddddd
        let hi = (self.0[1] as u16 & 0b1) << 8;
        let lo = self.0[3] as u16;
        hi | lo
    }
}

impl StandardObject {
    pub fn new_screen(&self) -> bool {
        // N----- -------- --------
        // new_screen = N
        (self.0[0] >> 7) != 0
    }

    pub fn std_obj_num(&self) -> StandardObjectID {
        // -BB----- bbbb---- --------
        // std_obj_num = BBbbbb
        let hi = (self.0[0] >> 1) & 0b110000;
        let lo = (self.0[1] >> 4) & 0b1111;
        hi | lo
    }

    pub fn ext_obj_num(&self) -> Option<ExtendedObjectID> {
        // -------- -------- NNNNNNNN
        // ext_obj_num = NNNNNNNN
        self.is_extended().then_some(self.0[2])
    }

    pub fn xy_pos(&self) -> (u8, u8) {
        // ---YYYYY ----XXXX --------
        // xy_pos = (XXXX, YYYYY)
        let x = self.0[1] & 0b1111;
        let y = self.0[0] & 0b11111;
        (x, y)
    }

    pub fn settings(&self) -> u8 {
        // -------- -------- SSSSSSSS
        // settings = SSSSSSSS
        self.0[2]
    }

    pub fn is_extended(&self) -> bool {
        self.std_obj_num() == 0
    }
}

impl ExtendedOtherObject {
    /// Extended object number (byte 2 of the 3-byte instance).
    pub fn ext_obj_num(&self) -> ExtendedObjectID {
        self.0[2]
    }
}

impl ScreenJumpObject {
    pub fn screen_number(&self) -> u8 {
        // ---HHHHH -------- --------
        // screen_number = HHHHH
        self.0[0] & 0b11111
    }
}

impl ObjectInstance {
    pub fn is_extended(&self) -> bool {
        match self {
            ObjectInstance::Standard(i) => i.is_extended(),
            ObjectInstance::Extended(_) => true,
        }
    }
}

impl ObjectLayer {
    fn parse_object(input: &[u8]) -> IResult<&[u8], ObjectInstance> {
        let (input, first_three) = take(3usize)(input)?;
        if first_three[0] & 0b01100000 == 0 && first_three[1] & 0b11110000 == 0 {
            // Extended objects
            match first_three[2] {
                0 => {
                    let (input, last) = take(1usize)(input)?;
                    let instance = ExtendedInstance::Exit(ExitObject([first_three, last].concat().try_into().unwrap()));
                    Ok((input, ObjectInstance::Extended(instance)))
                }
                1 => {
                    let instance = ExtendedInstance::ScreenJump(ScreenJumpObject(first_three.try_into().unwrap()));
                    Ok((input, ObjectInstance::Extended(instance)))
                }
                _ => {
                    let instance = ExtendedInstance::Other(ExtendedOtherObject(first_three.try_into().unwrap()));
                    Ok((input, ObjectInstance::Extended(instance)))
                }
            }
        } else {
            // Standard objects
            let instance = StandardObject(first_three.try_into().unwrap());
            Ok((input, ObjectInstance::Standard(instance)))
        }
    }

    /// Returns self and the number of bytes consumed by parsing.
    pub fn parse(input: &[u8]) -> IResult<&[u8], (Self, usize)> {
        let (rest, (objects, _)) = many_till(Self::parse_object, tag(&[0xFFu8]))(input)?;
        let bytes_consumed = input.len() - rest.len();
        let raw_bytes = input[..bytes_consumed].to_vec();
        Ok((rest, (Self { _objects: objects, raw_bytes }, bytes_consumed)))
    }

    /// Returns the parsed object instances (standard and extended), in ROM order.
    pub fn objects(&self) -> &[ObjectInstance] {
        &self._objects
    }

    /// Returns the raw bytes of this object layer including the 0xFF terminator.
    pub fn as_bytes(&self) -> &[u8] {
        &self.raw_bytes
    }
}

#[cfg(test)]
mod terminator_tests {
    use super::*;

    /// The game stops when the byte at the pointer is `0xFF`, before trying to
    /// read another object - SMWDisX `bank_05.asm:793`:
    ///
    /// ```text
    /// LDA.B [Layer1DataPtr],Y
    /// CMP.B #$FF      ; If the next byte is xFF, return
    /// BEQ +
    /// JMP LoadLevelData
    /// + RTS
    /// ```
    ///
    /// This pins that the parser does the same: one ordinary object plus the
    /// terminator consumes exactly the stream and leaves nothing behind.
    #[test]
    fn stops_at_the_terminator() {
        let raw = [0x10u8, 0x21, 0x00, 0xFF];
        let (_, (layer, consumed)) = ObjectLayer::parse(&raw).unwrap();
        assert_eq!(layer.objects().len(), 1);
        assert_eq!(consumed, raw.len(), "parse did not consume exactly the whole stream");
    }

    /// Same, with the terminator followed by bytes that would parse as more
    /// objects. The game never looks at them.
    #[test]
    fn ignores_data_after_the_terminator() {
        let raw = [0x10u8, 0x21, 0x00, 0xFF, 0x53, 0x54, 0x41, 0x52, 0x16, 0x00, 0xE9, 0xFF];
        let (_, (layer, consumed)) = ObjectLayer::parse(&raw).unwrap();
        assert_eq!(layer.objects().len(), 1, "objects after the terminator were parsed");
        assert_eq!(consumed, 4, "parse ran past the terminator");
    }
}
