//! Purpose:
//! Stream predicates, options, select, and include-path resolution.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;
use crate::codegen::lower_inst::receiver_place::ReceiverPlace;

/// Lowers `stream_isatty(stream)`.
pub(crate) fn lower_stream_isatty(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_isatty", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "stream_isatty")?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the descriptor to the runtime terminal probe
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_isatty");
    store_if_result(ctx, inst)
}

/// Lowers `stream_set_blocking(stream, enable)`.
pub(crate) fn lower_stream_set_blocking(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_set_blocking", 2)?;
    let stream = expect_operand(inst, 0)?;
    let enable = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "stream_set_blocking")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    require_int_or_bool(
        ctx.load_value_to_result(enable)?.codegen_repr(),
        "stream_set_blocking enable",
    )?;
    let wrapper = ctx.next_label("set_blocking_wrapper");
    let after = ctx.next_label("set_blocking_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // pass the blocking flag as the native helper's second argument
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("mov w9, #0x4000");                         // materialize the high half of USER_WRAPPER_FD_BASE
            ctx.emitter.instruction("lsl w9, w9, #16");                         // form the synthetic wrapper fd base 0x40000000
            ctx.emitter.instruction("cmp x0, x9");                              // test whether the handle is a synthetic wrapper fd
            ctx.emitter.instruction(&format!("b.ge {}", wrapper));              // dispatch synthetic handles to stream_set_option
            abi::emit_call_label(ctx.emitter, "__rt_stream_set_blocking");
            ctx.emitter.instruction(&format!("b {}", after));                   // skip wrapper dispatch after the native fd update
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov x2, x1");                              // pass the blocking flag as wrapper option arg1
            ctx.emitter.instruction(
                &format!("mov x1, #{}", STREAM_OPTION_BLOCKING)
            );                                                                  // select STREAM_OPTION_BLOCKING
            ctx.emitter.instruction("mov x3, #0");                              // pass zero as wrapper option arg2
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_set_option");
            ctx.emitter.label(&after);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // pass the blocking flag as the native helper's second argument
            abi::emit_pop_reg(ctx.emitter, "rdi");
            ctx.emitter.instruction("mov r9d, 0x40000000");                     // materialize USER_WRAPPER_FD_BASE for synthetic handles
            ctx.emitter.instruction("cmp rdi, r9");                             // test whether the handle is a synthetic wrapper fd
            ctx.emitter.instruction(&format!("jge {}", wrapper));               // dispatch synthetic handles to stream_set_option
            abi::emit_call_label(ctx.emitter, "__rt_stream_set_blocking");
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip wrapper dispatch after the native fd update
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov rdx, rsi");                            // pass the blocking flag as wrapper option arg1
            ctx.emitter.instruction(
                &format!("mov rsi, {}", STREAM_OPTION_BLOCKING)
            );                                                                  // select STREAM_OPTION_BLOCKING
            ctx.emitter.instruction("xor ecx, ecx");                            // pass zero as wrapper option arg2
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_set_option");
            ctx.emitter.label(&after);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `stream_set_chunk_size(stream, size)` and returns the previous size.
pub(crate) fn lower_stream_set_chunk_size(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_set_chunk_size", 2)?;
    let stream = expect_operand(inst, 0)?;
    let size = expect_operand(inst, 1)?;
    let default_label = ctx.next_label("stream_chunk_default");
    let have_old_label = ctx.next_label("stream_chunk_have_old");
    let done_label = ctx.next_label("stream_chunk_done");
    load_stream_fd_to_result(ctx, stream, "stream_set_chunk_size")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    require_int(
        ctx.load_value_to_result(size)?.codegen_repr(),
        "stream_set_chunk_size size",
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // keep the new chunk size while restoring the stream fd
            abi::emit_pop_reg(ctx.emitter, "x2");
            // -- descriptors with no chunk-size slot (negative or past the table) report the default --
            crate::codegen_support::fd_tables::emit_branch_if_fd_out_of_table(ctx.emitter, "x2", &default_label);
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_chunk_size");
            ctx.emitter.instruction("ldr x10, [x9, x2, lsl #3]");               // load the previous per-fd chunk size
            ctx.emitter.instruction(&format!("cbnz x10, {}", have_old_label));  // keep a previously stored size when present
            ctx.emitter.instruction("mov x10, #8192");                          // use PHP's default stream chunk size
            ctx.emitter.label(&have_old_label);
            ctx.emitter.instruction("str x1, [x9, x2, lsl #3]");                // store the new chunk size for this fd
            ctx.emitter.instruction("mov x0, x10");                             // return the previous chunk size
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the default-only path
            ctx.emitter.label(&default_label);
            ctx.emitter.instruction("mov x0, #8192");                           // report PHP's default chunk size
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // keep the new chunk size while restoring the stream fd
            abi::emit_pop_reg(ctx.emitter, "rdi");
            // -- descriptors with no chunk-size slot (negative or past the table) report the default --
            crate::codegen_support::fd_tables::emit_branch_if_fd_out_of_table(ctx.emitter, "rdi", &default_label);
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_chunk_size");
            ctx.emitter.instruction("mov rax, QWORD PTR [r9 + rdi * 8]");       // load the previous per-fd chunk size
            ctx.emitter.instruction("test rax, rax");                           // check whether a previous size exists
            ctx.emitter.instruction(&format!("jnz {}", have_old_label));        // keep a previously stored size when present
            ctx.emitter.instruction("mov eax, 8192");                           // use PHP's default stream chunk size
            ctx.emitter.label(&have_old_label);
            ctx.emitter.instruction("mov QWORD PTR [r9 + rdi * 8], rsi");       // store the new chunk size for this fd
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the default-only path
            ctx.emitter.label(&default_label);
            ctx.emitter.instruction("mov eax, 8192");                           // report PHP's default chunk size
            ctx.emitter.label(&done_label);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers stream read/write buffer setters as successful no-ops.
pub(crate) fn lower_stream_set_buffer(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_set_buffer", 2, 2)?;
    for operand in &inst.operands {
        ctx.load_value_to_result(*operand)?;
    }
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    store_if_result(ctx, inst)
}

/// Lowers `stream_set_timeout(stream, seconds, microseconds?)`.
pub(crate) fn lower_stream_set_timeout(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_set_timeout", 2, 3)?;
    let stream = expect_operand(inst, 0)?;
    let seconds = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "stream_set_timeout")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    require_int(
        ctx.load_value_to_result(seconds)?.codegen_repr(),
        "stream_set_timeout seconds",
    )?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if inst.operands.len() == 3 {
                let usec = expect_operand(inst, 2)?;
                require_int(
                    ctx.load_value_to_result(usec)?.codegen_repr(),
                    "stream_set_timeout microseconds",
                )?;
                ctx.emitter.instruction("mov x2, x0");                          // pass explicit microseconds as the third runtime argument
            } else {
                ctx.emitter.instruction("mov x2, #0");                          // default omitted microseconds to zero
            }
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            if inst.operands.len() == 3 {
                let usec = expect_operand(inst, 2)?;
                require_int(
                    ctx.load_value_to_result(usec)?.codegen_repr(),
                    "stream_set_timeout microseconds",
                )?;
                ctx.emitter.instruction("mov rdx, rax");                        // pass explicit microseconds as the third runtime argument
            } else {
                ctx.emitter.instruction("xor edx, edx");                        // default omitted microseconds to zero
            }
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    lower_stream_timeout_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `stream_select(read, write, except, seconds, microseconds?)`.
pub(crate) fn lower_stream_select(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_select", 4, 5)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    for idx in 0..3 {
        let value = expect_operand(inst, idx)?;
        separate_stream_select_set(ctx, value)?;
        load_stream_select_set_to_result(ctx, value)?;
        abi::emit_push_reg(ctx.emitter, result_reg);
    }
    let seconds = expect_operand(inst, 3)?;
    ctx.load_value_to_result(seconds)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    if inst.operands.len() == 5 {
        let microseconds = expect_operand(inst, 4)?;
        ctx.load_value_to_result(microseconds)?;
    } else {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #0");                          // default omitted microseconds to zero
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xor eax, eax");                        // default omitted microseconds to zero
            }
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x4, x0");                              // pass microseconds as the fifth runtime argument
            abi::emit_pop_reg(ctx.emitter, "x3");
            abi::emit_pop_reg(ctx.emitter, "x2");
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r8, rax");                             // pass microseconds as the fifth runtime argument
            abi::emit_pop_reg(ctx.emitter, "rcx");
            abi::emit_pop_reg(ctx.emitter, "rdx");
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_select");
    store_if_result(ctx, inst)
}

/// Splits a shared `stream_select()` descriptor set before the runtime compacts it in place.
///
/// The runtime drops the descriptors that are not ready by rewriting the array it is handed, so
/// a set still shared with another variable (`$read = $listeners;`) must be copied first, as PHP
/// separates a by-reference argument before writing it. As for the sort family, the receiver
/// first gives the split helper an owner of its own (a parameter's copy and a by-reference
/// parameter are borrowed views, which the helper would otherwise see as unshared), and the unique
/// copy is published back to the place the set was read from. A boxed set keeps its storage: it
/// is unboxed only as a borrowed view.
fn separate_stream_select_set(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let helper = match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Array(_) => "__rt_array_ensure_unique",
        PhpType::AssocArray { .. } => "__rt_hash_ensure_unique",
        PhpType::Mixed | PhpType::Union(_) => return separate_boxed_stream_select_set(ctx, value),
        _ => return Ok(()),
    };
    let receiver = ReceiverPlace::resolve(ctx, value)?;
    receiver.prepare_consuming_storeback(ctx, value)?;
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(value, arg_reg)?;
    abi::emit_call_label(ctx.emitter, helper);
    ctx.store_result_value(value)?;
    receiver.store_back_after_consuming_split(ctx, value)
}

/// Splits a boxed descriptor set (a set local widened to `mixed`, as one copied from a parameter
/// is) when its cell holds an indexed array, the only boxed set the runtime walks.
///
/// The cell is made unique first, as `sort()` does for a boxed receiver, and published back; the
/// array inside it is then retained, split, and installed in the cell, which retires the old
/// payload owner. A box holding anything else (`null` for an absent set) is left untouched, and
/// so is a receiver with no place to publish the split cell to.
fn separate_boxed_stream_select_set(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, value)?;
    if receiver.require_writable("stream_select").is_err() {
        return Ok(());
    }
    let done = ctx.next_label("stream_select_set_separated");
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {done}"));                // no cell: nothing to split
            ctx.emitter.instruction("ldr x9, [x0]");                            // read the cell's runtime tag
            ctx.emitter.instruction("cmp x9, #4");                              // runtime tag 4 = indexed-array payload
            ctx.emitter.instruction(&format!("b.ne {done}"));                   // a null or other box passes no set to split
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // no cell: nothing to split
            ctx.emitter.instruction(&format!("jz {done}"));                     // skip the split for a missing cell
            ctx.emitter.instruction("cmp QWORD PTR [rax], 4");                  // runtime tag 4 = indexed-array payload
            ctx.emitter.instruction(&format!("jne {done}"));                    // a null or other box passes no set to split
        }
    }
    receiver.prepare_consuming_storeback(ctx, value)?;
    ctx.load_value_to_reg(value, arg0)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_cell_ensure_unique");
    ctx.store_result_value(value)?;
    receiver.store_back_after_consuming_split(ctx, value)?;
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // take the unique cell's indexed-array payload
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");            // take the unique cell's indexed-array payload
        }
    }
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Array(Box::new(PhpType::Mixed)));
    abi::emit_reg_move(ctx.emitter, arg0, result);
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    abi::emit_push_reg(ctx.emitter, result);
    crate::codegen::lower_inst::builtins::arrays::install_boxed_array_payload(ctx, value, 4)?;
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&done);
    Ok(())
}

/// Loads one `stream_select()` descriptor set into the result register as the array pointer the
/// runtime walks, or zero for an absent set: a `null` argument (`$write = null`, PHP's usual
/// idiom), or a boxed `?array` holding no indexed array. A null set used to reach the runtime as
/// the null sentinel, which it read as an array header and crashed on.
fn load_stream_select_set_to_result(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let ty = ctx.load_value_to_result(value)?;
    match ty.codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } => {}
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #4");                      // runtime tag 4 = indexed-array payload
                    ctx.emitter.instruction("csel x0, x1, xzr, eq");            // keep the array pointer, or pass no set
                }
                Arch::X86_64 => {
                    let kept = ctx.next_label("stream_select_set_kept");
                    ctx.emitter.instruction("cmp rax, 4");                      // runtime tag 4 = indexed-array payload
                    ctx.emitter.instruction("mov rax, rdi");                    // take the unboxed array pointer
                    ctx.emitter.instruction(&format!("je {kept}"));             // an indexed array is a descriptor set
                    ctx.emitter.instruction("xor eax, eax");                    // anything else (null) passes no set
                    ctx.emitter.label(&kept);
                }
            }
        }
        _ => match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #0");                          // a null argument passes no set
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xor eax, eax");                        // a null argument passes no set
            }
        },
    }
    Ok(())
}

/// Lowers `stream_resolve_include_path(filename)` as realpath-backed `string|false`.
pub(crate) fn lower_stream_resolve_include_path(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_resolve_include_path", 1)?;
    let filename = expect_operand(inst, 0)?;
    load_string_to_result(ctx, filename, "stream_resolve_include_path")?;
    abi::emit_call_label(ctx.emitter, "__rt_realpath");
    box_owned_string_or_false_result(ctx, "stream_resolve_include_path");
    store_if_result(ctx, inst)
}

