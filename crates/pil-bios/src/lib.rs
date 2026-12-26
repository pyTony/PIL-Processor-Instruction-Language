//! The PC/AT and VGA BIOS firmware on top of `pil_pc::Machine<F>`.
//!
//! Everything here works on any `Machine<F>` without naming Dine's DOS or
//! host front ends: a booted operating system (`Machine<Bios>` or Dine's
//! booted session) and Dine's DOS (`Machine<Dos>`) share the same BIOS
//! interrupt services, vector entries, fonts and parameter tables.
use pil_cpu::address::{MemoryContext,SegmentCache,SegmentRegister};
use pil_cpu::memory::{MemWidth,Ram};
use pil_pc::Machine;

mod acpi;
mod apm;
pub mod block_move;
pub mod boot;
pub mod color_text;
pub mod console;
pub mod disk;
pub mod int09;
pub mod int09_rom;
pub mod int10_rom;
pub mod int14;
pub mod planar;
pub mod rom_font;
pub mod services;
pub mod vbe;
mod pci;
pub mod vectors;
pub mod video_parameters;

pub use rom_font::rom;
pub use services::{bios_ticks,bios_timer,deliver_pending_timer,dispatch,halt_tick,timer_interrupt,timer_interrupt_at};

/// Plain BIOS firmware for a machine with no host DOS layer (`Machine<Bios>`).
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Bios;

/// Whether keyboard scan codes go through IRQ1 to a guest INT 09h handler.
pub fn keyboard_irq_owned<F>(p:&Machine<F>)->Result<bool,String>{
    Ok(!p.rom_mode&&(!p.image.real_mode||vectors::reachable(p,p.speaker.pic.keyboard_vector())?))
}

/// VGA sequencer, graphics controller and attribute ports under BIOS rules.
pub fn vga_controller_io<F>(p:&mut Machine<F>,port:u16,input:bool,value:u16,word:bool)->Result<u16,String>{
    planar::io(p,port,input,value,word)?.ok_or_else(||format!("port {port:04x}h is not a VGA controller port"))
}

impl pil_pc::Firmware for Bios{
    fn keyboard_irq_owned(p:&Machine<Self>)->Result<bool,String>{keyboard_irq_owned(p)}
    fn deliver_irq(p:&mut Machine<Self>,vector:u8)->Result<(),String>{vectors::deliver_irq(p,vector)}
    fn vga_controller_io(p:&mut Machine<Self>,port:u16,input:bool,value:u16,word:bool)->Result<u16,String>{
        vga_controller_io(p,port,input,value,word)
    }
}
