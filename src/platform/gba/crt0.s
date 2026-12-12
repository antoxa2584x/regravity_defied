.section .text.prologue
.global _start
.arm

_start:
    b reset

@ GBA Header (partial/simple)
.org 0x04
.space 156 @ ROM Logo (156 bytes, overwritten by gbafix.py post-build)
.space 12  @ Game Title
.space 4   @ Game Code
.space 2   @ Maker Code
.byte 0x96 @ Fixed value
.byte 0x00 @ Unit code
.byte 0x00 @ Device type
.space 7   @ Reserved
.byte 0x00 @ Software version
.byte 0x00 @ Complement check
.space 2   @ Reserved

reset:
    mov r0, #0x12 @ Switch to IRQ mode
    msr cpsr_c, r0
    ldr sp, =0x03007FA0 @ Set IRQ stack

    mov r0, #0x1F @ Switch to System mode
    msr cpsr_c, r0
    ldr sp, =0x03007F00 @ Set System stack

    @ Copy data from ROM to IWRAM
    ldr r0, =__data_load
    ldr r1, =__data_start
    ldr r2, =__data_end
copy_data:
    cmp r1, r2
    ldrlo r3, [r0], #4
    strlo r3, [r1], #4
    blo copy_data

    @ Clear BSS
    ldr r0, =0
    ldr r1, =__bss_start
    ldr r2, =__bss_end
clear_bss:
    cmp r1, r2
    strlo r0, [r1], #4
    blo clear_bss

    @ Copy IWRAM code (physics hot path) from ROM to IWRAM
    ldr r0, =__iwram_code_load
    ldr r1, =__iwram_code_start_sym
    ldr r2, =__iwram_code_end_sym
copy_iwram:
    cmp r1, r2
    ldrlo r3, [r0], #4
    strlo r3, [r1], #4
    blo copy_iwram

    ldr r0, =main
    bx r0

infinite_loop:
    b infinite_loop

@ IRQ handler, called (in ARM mode) by the BIOS dispatcher through the pointer
@ at 0x03007FFC. Acknowledges the pending interrupts in REG_IF and ORs them into
@ the BIOS IntrCheck flags (0x03007FF8, reached through its mirror at
@ 0x03FFFFF8 = 0x04000000 - 8) so VBlankIntrWait (swi 0x05) can return.
@ Timer 2 fires when the crash SFX has played to the end (see sound_gba.c): stop
@ its DMA and timers right here, so the end of the clip is exact no matter how
@ long the current frame takes. Lives in IWRAM: copied there at boot with the
@ rest of .iwram.text.
.section .iwram.text, "ax", %progbits
.arm
.align 2
.global irq_handler
irq_handler:
    mov   r0, #0x04000000
    ldr   r1, [r0, #0x200]          @ r1 = IE | (IF << 16)
    and   r1, r1, r1, lsr #16       @ r1 = IE & IF (interrupts to acknowledge)
    add   r3, r0, #0x200
    strh  r1, [r3, #2]              @ REG_IF: write-1-to-clear
    tst   r1, #0x20                 @ Timer 2: crash SFX finished
    beq   1f
    mov   r2, #0
    strh  r2, [r0, #0xC6]           @ REG_DMA1CNT_H: stop the FIFO DMA
    add   r3, r0, #0x100
    strh  r2, [r3, #0x06]           @ REG_TM1CNT_H: stop the sample clock
    strh  r2, [r3, #0x0A]           @ REG_TM2CNT_H: stop the sample counter
1:
    ldrh  r2, [r0, #-8]             @ BIOS IntrCheck flags
    orr   r2, r2, r1
    strh  r2, [r0, #-8]
    bx    lr
