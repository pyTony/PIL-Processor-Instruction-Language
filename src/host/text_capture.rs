//! Host transcript of scrolling VGA text. Keep the editable viewport in
//! memory and commit rows as they leave it, including repeated messages.
use super::{graphics_mode,Session,glyph};
use std::io::{self,Write};

struct Page{
    columns:usize,
    origin:Option<u16>,
    text:Vec<u8>,
}
impl Page{
    fn read(session:&Session)->Result<Option<Self>,String>{
        let p=session.machine().ok_or("session state lost")?;
        if graphics_mode(p){return Ok(None);}
        // Booted consoles can scroll several times before the next retrace.
        // Follow the programmed CRTC address rather than the last painted frame.
        let origin=(p.booted||p.vga.start_override).then(||p.vga.start()&0x3fff);
        let (cells,_,columns,_,_)=if let Some(start)=origin{
            session.screen_at_origin(u32::from(start)*2,false,false)?
        }else{session.screen_with_margin(false,false)?};
        if columns==0||cells.is_empty(){return Err("Empty text grid".into());}
        Ok(Some(Self{columns:columns as usize,origin,text:cells.into_iter().step_by(2).collect()}))
    }

    fn scrolled(&self,next:&Self)->usize{
        let width=self.columns;
        let rows=self.text.len()/width;
        if let (Some(a),Some(b))=(self.origin,next.origin){
            let delta=usize::from(b.wrapping_sub(a)&0x3fff);
            if delta>0&&delta%width==0&&delta<=self.text.len(){return delta/width;}
        }
        // Software scroll, or a hardware scroll wrapping back to the
        // beginning of video RAM. The former last line may have changed.
        let body=(rows-1)*width;
        if self.text[..body]==next.text[..body]{return 0;}
        // The first scroll can also fill several previously empty rows.
        // Match only the completed lines from the previous sample.
        let completed=self.text.iter().rposition(|&b|b!=0&&b!=b' ').map_or(0,|i|i/width);
        for n in 1..completed{
            let source=&self.text[n*width..completed*width];
            let matched=source.iter().zip(&next.text).take_while(|(a,b)|a==b).count();
            if matched<width||self.text[..matched]==next.text[..matched]{continue;}
            // A sample may land in the middle of a forward row copy.
            // Count its displacement once the top has moved and the
            // untouched suffix still matches the previous frame.
            if matched==source.len()||self.text[matched..]==next.text[matched..]{
                return n;
            }
        }
        0
    }

    fn write_rows(&self,out:&mut impl Write,rows:usize)->io::Result<()>{
        for row in self.text.chunks_exact(self.columns).take(rows){
            let line:String=row.iter().copied().map(glyph).collect();
            writeln!(out,"{}",line.trim_end())?;
        }
        Ok(())
    }
    fn finish(&self,out:&mut impl Write)->io::Result<()>{
        let used=self.text.iter().rposition(|&b|b!=0&&b!=b' ').map_or(0,|i|i/self.columns+1);
        self.write_rows(out,used)
    }
}

pub(super) struct Capture{
    path:String,
    out:std::io::BufWriter<std::fs::File>,
    page:Option<Page>,
}
impl Capture{
    pub(super) fn toggle(slot:&mut Option<Self>,session:&Session)->Result<String,String>{
        if let Some(mut capture)=slot.take(){
            capture.finish().map_err(|e|format!("Cannot finish {}: {e}",capture.path))?;
            return Ok(format!("Saved {}",capture.path));
        }
        let page=Page::read(session)?.ok_or("Text capture needs VGA text mode")?;
        let timestamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(|e|e.to_string())?.as_nanos();
        let path=format!("PILdos-text-{}-{timestamp}.txt",std::process::id());
        let file=std::fs::OpenOptions::new().create_new(true).write(true).open(&path)
            .map_err(|e|format!("Cannot create {path}: {e}"))?;
        let message=format!("Capturing text to {path}");
        *slot=Some(Self{path,out:io::BufWriter::new(file),page:Some(page)});
        Ok(message)
    }
    pub(super) fn sample(&mut self,session:&Session)->Result<(),String>{
        let next=Page::read(session)?;
        if let Some(old)=self.page.take(){
            match &next{
                Some(page) if old.columns==page.columns&&old.text.len()==page.text.len()=>
                    old.write_rows(&mut self.out,old.scrolled(page)),
                _=>old.finish(&mut self.out),
            }.map_err(|e|format!("Cannot write {}: {e}",self.path))?;
        }
        self.page=next;
        Ok(())
    }
    fn finish(&mut self)->io::Result<()>{
        if let Some(last)=self.page.take(){last.finish(&mut self.out)?;}
        self.out.flush()
    }
}
impl Drop for Capture{
    fn drop(&mut self){
        if let Err(e)=self.finish(){eprintln!("Cannot finish {}: {e}",self.path);}
    }
}

#[cfg(test)]
#[path="../../tests/unit/text_capture.rs"]
mod tests;
