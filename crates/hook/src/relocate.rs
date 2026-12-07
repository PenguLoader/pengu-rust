//! The stub's code: the whole instructions the patch replaces, moved to where
//! the stub runs, then a jump back to the instruction after them.
//!
//! Nothing here touches memory. It reads the target's bytes and returns the
//! stub's, so every case is tested without running either.

use iced_x86::{
    BlockEncoder, BlockEncoderOptions, Code, Decoder, DecoderOptions, FlowControl, Instruction,
    InstructionBlock,
};

use crate::Error;

/// The patch's length: `movabs rax, imm64` is 10 bytes and `jmp rax` 2.
pub(crate) const PATCH_LEN: usize = 12;

/// How much of the target to read: enough to decode an instruction that
/// starts on the patch's last byte, 15 bytes being x86-64's longest.
pub(crate) const READ_LEN: usize = PATCH_LEN + 14;

/// What the patch writes past its own bytes, up to the end of the last
/// instruction it cut: `int3`, so a jump into the middle stops there.
pub(crate) const INT3: u8 = 0xCC;
const NOP: u8 = 0x90;

/// The patch: `movabs rax, destination; jmp rax`.
///
/// RAX carries no argument at a function's entry, in the Windows convention
/// or the System V one, so the patch may clobber it. It moves control with a
/// `jmp`, never a `ret`: under CET's shadow stack, a `ret` that no `call`
/// matched ends the process.
pub(crate) fn patch(destination: u64) -> [u8; PATCH_LEN] {
    let [a, b, c, d, e, f, g, h] = destination.to_le_bytes();
    [0x48, 0xB8, a, b, c, d, e, f, g, h, 0xFF, 0xE0]
}

/// The stub for the function at `target`, whose first bytes are `code`.
#[derive(Debug)]
pub(crate) struct Relocated {
    /// How many of the target's bytes the patch replaces: at least
    /// `PATCH_LEN`, and up to the end of the last instruction it cuts.
    pub(crate) covered: usize,
    /// The stub's code, encoded for the address it was planned at.
    pub(crate) code: Vec<u8>,
}

/// Plan the stub for the function at `target`, whose first bytes are `code`,
/// to run at `stub`.
///
/// Branches and RIP-relative operands in the moved instructions are
/// re-encoded for `stub`. A branch that lands inside the moved instructions
/// is re-targeted to its copy. A branch that no longer reaches its target
/// becomes `jmp [rip+x]` through a pointer stored in the stub, and a
/// RIP-relative operand that no longer reaches is an error, so `stub` should
/// be near `target`.
pub(crate) fn relocate(code: &[u8], target: u64, stub: u64) -> Result<Relocated, Error> {
    let mut decoder = Decoder::with_ip(64, code, target, DecoderOptions::NONE);
    let mut moved = Vec::new();
    let mut covered = 0;
    let mut ends = false;

    while covered < PATCH_LEN && !ends {
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return Err(Error::Undecodable { offset: covered });
        }
        match instruction.flow_control() {
            FlowControl::Next
            | FlowControl::ConditionalBranch
            | FlowControl::Call
            | FlowControl::IndirectCall => {}
            // The function's last instruction, as in an import thunk, which
            // is a lone `jmp [rip+x]`. Its copy needs no jump back.
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => ends = true,
            FlowControl::Return => return Err(Error::Return { offset: covered }),
            FlowControl::Interrupt | FlowControl::Exception | FlowControl::XbeginXabortXend => {
                return Err(Error::Unmovable { offset: covered });
            }
        }
        covered += instruction.len();
        moved.push(instruction);
    }

    if ends && covered < PATCH_LEN {
        // The function ends before the patch does. What the patch writes past
        // it has to be the padding between functions, never the next one.
        let past = code.get(covered..PATCH_LEN).ok_or(Error::Unreadable)?;
        if !past.iter().all(|&byte| byte == INT3 || byte == NOP) {
            return Err(Error::TooShort { len: covered });
        }
        covered = PATCH_LEN;
    } else if !ends {
        // Back to the first instruction the patch left whole. Its own IP
        // stays 0: an IP equal to the target would make it a jump to itself.
        let back = Instruction::with_branch(Code::Jmp_rel32_64, target + covered as u64)
            .map_err(|error| Error::Encode(error.to_string()))?;
        moved.push(back);
    }

    let block = InstructionBlock::new(&moved, stub);
    let encoded = BlockEncoder::encode(64, block, BlockEncoderOptions::NONE)
        .map_err(|error| Error::Encode(error.to_string()))?;
    Ok(Relocated {
        covered,
        code: encoded.code_buffer,
    })
}

/// Whether `code`, which starts at `ip`, holds a return instruction.
#[cfg(test)]
pub(crate) fn has_return(code: &[u8], ip: u64) -> bool {
    Decoder::with_ip(64, code, ip, DecoderOptions::NONE)
        .into_iter()
        .any(|instruction| instruction.flow_control() == FlowControl::Return)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: u64 = 0x7FF6_1000_0000;
    const NEAR: u64 = TARGET - 0x10_0000;

    /// `push rbx; sub rsp, 20h; mov rax, rcx; add rax, rax; add rax, rdx`:
    /// the patch's 12 bytes cut the fifth instruction, so five move.
    const PROLOGUE: [u8; 18] = [
        0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xC8, 0x48, 0x01, 0xC0, 0x48, 0x01, 0xD0, 0x48,
        0x83, 0xC4, 0x20,
    ];

    fn padded(code: &[u8]) -> Vec<u8> {
        let mut bytes = code.to_vec();
        bytes.resize(READ_LEN, INT3);
        bytes
    }

    fn decode(code: &[u8], ip: u64) -> Vec<Instruction> {
        Decoder::with_ip(64, code, ip, DecoderOptions::NONE)
            .into_iter()
            .collect()
    }

    #[test]
    fn the_patch_is_movabs_then_jmp_rax() {
        let bytes = patch(0x1122_3344_5566_7788);
        let instructions = decode(&bytes, TARGET);
        assert_eq!(instructions.len(), 2);
        assert_eq!(instructions[0].code(), Code::Mov_r64_imm64);
        assert_eq!(instructions[0].immediate64(), 0x1122_3344_5566_7788);
        assert_eq!(instructions[1].code(), Code::Jmp_rm64);
        assert!(!has_return(&bytes, TARGET));
    }

    #[test]
    fn a_prologue_moves_whole_instructions_and_jumps_back() {
        let relocated = relocate(&padded(&PROLOGUE), TARGET, NEAR).unwrap();
        assert_eq!(relocated.covered, 14);

        let stub = decode(&relocated.code, NEAR);
        let moved: Vec<Code> = stub.iter().map(Instruction::code).collect();
        assert_eq!(
            moved,
            [
                Code::Push_r64,
                Code::Sub_rm64_imm8,
                Code::Mov_rm64_r64,
                Code::Add_rm64_r64,
                Code::Add_rm64_r64,
                Code::Jmp_rel32_64,
            ]
        );
        assert_eq!(stub[5].near_branch_target(), TARGET + 14);
        assert!(!has_return(&relocated.code, NEAR));
    }

    #[test]
    fn a_rip_relative_operand_still_names_the_same_address() {
        // mov rax, [rip+39h]; add rax, rcx; add rax, rdx
        let code = [
            0x48, 0x8B, 0x05, 0x39, 0x00, 0x00, 0x00, 0x48, 0x01, 0xC8, 0x48, 0x01, 0xD0,
        ];
        let relocated = relocate(&padded(&code), TARGET, NEAR).unwrap();
        assert_eq!(relocated.covered, 13);

        let stub = decode(&relocated.code, NEAR);
        assert!(stub[0].is_ip_rel_memory_operand());
        assert_eq!(stub[0].ip_rel_memory_address(), TARGET + 0x40);
    }

    #[test]
    fn a_rip_relative_operand_out_of_reach_is_refused() {
        let code = [
            0x48, 0x8B, 0x05, 0x39, 0x00, 0x00, 0x00, 0x48, 0x01, 0xC8, 0x48, 0x01, 0xD0,
        ];
        let far = TARGET + 0x1_0000_0000;
        assert!(matches!(
            relocate(&padded(&code), TARGET, far),
            Err(Error::Encode(_))
        ));
    }

    #[test]
    fn a_short_branch_is_widened_to_reach_its_target_from_the_stub() {
        // test rcx, rcx; je +0Bh; mov rax, rcx; add rax, rdx; add rax, 0
        let code = [
            0x48, 0x85, 0xC9, 0x74, 0x0B, 0x48, 0x89, 0xC8, 0x48, 0x01, 0xD0, 0x48, 0x83, 0xC0,
            0x00,
        ];
        let relocated = relocate(&padded(&code), TARGET, NEAR).unwrap();
        assert_eq!(relocated.covered, 15);

        let stub = decode(&relocated.code, NEAR);
        assert_eq!(stub[1].code(), Code::Je_rel32_64);
        assert_eq!(stub[1].near_branch_target(), TARGET + 16);
    }

    #[test]
    fn a_branch_out_of_reach_becomes_a_jump_through_memory() {
        let far = TARGET + 0x1_0000_0000;
        let relocated = relocate(&padded(&PROLOGUE), TARGET, far).unwrap();

        let stub = decode(&relocated.code, far);
        let back = stub.iter().find(|i| i.code() == Code::Jmp_rm64).unwrap();
        assert!(back.is_ip_rel_memory_operand());
        let slot = usize::try_from(back.ip_rel_memory_address() - far).unwrap();
        let pointer = u64::from_le_bytes(relocated.code[slot..slot + 8].try_into().unwrap());
        assert_eq!(pointer, TARGET + 14);
        assert!(!has_return(&relocated.code[..slot], far));
    }

    #[test]
    fn an_import_thunk_moves_alone_and_the_patch_spans_its_padding() {
        // jmp [rip+3Ah], then int3 to the next 16 bytes, as user32's exports.
        let code = [0xFF, 0x25, 0x3A, 0x00, 0x00, 0x00];
        let relocated = relocate(&padded(&code), TARGET, NEAR).unwrap();
        assert_eq!(relocated.covered, PATCH_LEN);

        let stub = decode(&relocated.code, NEAR);
        assert_eq!(stub.len(), 1);
        assert_eq!(stub[0].code(), Code::Jmp_rm64);
        assert_eq!(stub[0].ip_rel_memory_address(), TARGET + 0x40);
    }

    #[test]
    fn a_rex_thunk_moves_alone() {
        // rex.w jmp [rip+x], as kernel32's LoadLibraryW.
        let code = [0x48, 0xFF, 0x25, 0x21, 0xBD, 0x04, 0x00];
        let relocated = relocate(&padded(&code), TARGET, NEAR).unwrap();
        let stub = decode(&relocated.code, NEAR);
        assert_eq!(stub.len(), 1);
        assert_eq!(stub[0].ip_rel_memory_address(), TARGET + 7 + 0x4_BD21);
    }

    #[test]
    fn a_thunk_followed_by_code_is_refused() {
        // jmp [rip+x], then the next function at once.
        let code = [0xFF, 0x25, 0x3A, 0x00, 0x00, 0x00, 0x48, 0x89, 0xC8, 0xC3];
        assert_eq!(
            relocate(&padded(&code), TARGET, NEAR).unwrap_err(),
            Error::TooShort { len: 6 }
        );
    }

    #[test]
    fn a_return_inside_the_patch_is_refused() {
        // xor eax, eax; ret
        let code = [0x31, 0xC0, 0xC3];
        assert_eq!(
            relocate(&padded(&code), TARGET, NEAR).unwrap_err(),
            Error::Return { offset: 2 }
        );
    }

    #[test]
    fn an_interrupt_inside_the_patch_is_refused() {
        assert_eq!(
            relocate(&padded(&[0x90, 0xCC]), TARGET, NEAR).unwrap_err(),
            Error::Unmovable { offset: 1 }
        );
    }

    #[test]
    fn bytes_that_run_out_are_refused() {
        assert_eq!(
            relocate(&PROLOGUE[..9], TARGET, NEAR).unwrap_err(),
            Error::Undecodable { offset: 8 }
        );
    }
}
