//! Original Q12 guest image and host reference/image output.
use std::{fs,path::PathBuf};
pub fn validate(size:u32,iterations:u32)->Result<(),String>{
    if !(2..=256).contains(&size)||!size.is_power_of_two(){return Err("Mandelbrot size must be a power of two in 2..256".into());}
    if !(1..=64).contains(&iterations){return Err("Mandelbrot iterations must be 1..64".into());}Ok(())
}
pub fn guest_bytes(size:u32,iterations:u32)->Result<Vec<u8>,String>{
    validate(size,iterations)?;
    let mut bytes = Vec::new();
    for token in include_str!("../programs/mandelbrot.hex").split_whitespace() {
        match token {
            "{size}" => bytes.extend(size.to_le_bytes()),
            "{iterations}" => bytes.extend(iterations.to_le_bytes()),
            "{step}" => bytes.extend((12288 / size).to_le_bytes()),
            byte => bytes.push(u8::from_str_radix(byte, 16).map_err(|e| e.to_string())?),
        }
    }
    Ok(bytes)
}
// Mathematical reference: no decoder, CPU tokens or assembly execution.
pub fn reference(size:u32,iterations:u32)->Result<Vec<u8>,String>{
    validate(size,iterations)?;let mut pixels=Vec::new();let step=12288/i64::from(size);
    for row in 0..size{for col in 0..size{
        let(cx,cy)=(-8192+i64::from(col)*step,-6144+i64::from(row)*step);
        let(mut x,mut y,mut color)=(0i64,0i64,0u8);
        for n in 0..iterations{
            let(xx,yy)=(x*x,y*y);if xx+yy>4<<24{color=(n*4)as u8;break;}
            let next_x=((xx-yy)>>12)+cx;let next_y=((2*x*y)>>12)+cy;x=next_x;y=next_y;
        }pixels.push(color);
    }}Ok(pixels)
}
pub struct Render{pub pixels:Vec<u8>,pub steps:u64,pub seconds:f64,pub blocked:u32,pub cache:String,pub checkpoints:Vec<u8>}
pub fn bitmap(size:u32,pixels:&[u8])->Result<Vec<u8>,String>{
    if !(1..=256).contains(&size)||pixels.len()!=size as usize*size as usize{return Err("bitmap dimensions mismatch".into());}
    let stride=(size as usize*3+3)&!3;let length=54+stride*size as usize;let mut out=vec![0u8;length];out[..2].copy_from_slice(b"BM");
    for (at,value) in [(2,length as u32),(10,54),(14,40),(18,size),(22,size),(34,(stride*size as usize)as u32)]{out[at..at+4].copy_from_slice(&value.to_le_bytes());}
    out[26..28].copy_from_slice(&1u16.to_le_bytes());out[28..30].copy_from_slice(&24u16.to_le_bytes());
    for row in 0..size as usize{for col in 0..size as usize{let value=pixels[row*size as usize+col];let at=54+(size as usize-1-row)*stride+col*3;out[at..at+3].fill(value);}}Ok(out)
}
pub fn render_files(size:u32,iterations:u32)->Result<String,String>{
    validate(size,iterations)?;let result=super::debugger::render_mandelbrot(size,iterations)?;
    let root=PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(||"target".into()));
    let directory=std::env::current_dir().map_err(|e|e.to_string())?.join(root).join("mandelbrot").join(format!("{size}x{size}-i{iterations}"));
    fs::create_dir_all(&directory).map_err(|e|e.to_string())?;
    let mut pgm=format!("P5\n# fixed-point escape iterations, not calibrated luminance\n{size} {size}\n255\n").into_bytes();pgm.extend_from_slice(&result.pixels);
    let display:Vec<u8>=result.pixels.iter().map(|&value|if value==0{0}else{255-value}).collect();
    for (name,bytes) in [("mandelbrot.pgm",pgm),("mandelbrot.bmp",bitmap(size,&display)?)]{fs::write(directory.join(name),bytes).map_err(|e|e.to_string())?;}
    let report=format!("PASS: {size}x{size} Mandelbrot, {iterations} iterations max; {} serial pixels match independent Q12 reference.\n{} completed guest instructions; elapsed={:.3} ms; {} TX backpressure retries.\n{}\nEngine=PIL-token-interpreter; host time includes serial draining, excludes setup/reference checking/file output; not 386 cycles.\nImage: {}\nRaw image: {}",result.pixels.len(),result.steps,result.seconds*1000.0,result.blocked,result.cache,directory.join("mandelbrot.bmp").display(),directory.join("mandelbrot.pgm").display());
    fs::write(directory.join("report.txt"),&report).map_err(|e|e.to_string())?;Ok(report)
}
#[cfg(test)]
#[path="../tests/unit/mandelbrot.rs"]
mod tests;
