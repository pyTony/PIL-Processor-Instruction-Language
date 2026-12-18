//! The VGA text screen as a host picture: 9x16 character cells, 720x400 for
//! 80 columns, drawn with the BIOS 8x16 font (`crates/pil-bios/src/font8x16.txt`).
//!
//! As on a VGA in its standard text modes, the ninth column of a cell is the
//! background, except for the line-drawing characters C0h-DFh, which repeat
//! their eighth column there so that horizontal lines and blocks join. A
//! 40-column mode is drawn 360 pixels wide and doubled, as the VGA's halved
//! dot clock shows it. Nothing here reads guest memory: callers pass the
//! character/attribute pairs and the cursor.

#![cfg_attr(not(any(windows,all(unix,feature="x11"),test)),allow(dead_code,unused_imports))]
/// Cell width and height in pixels.
pub(crate) const CELL_WIDTH:usize=9;
pub(crate) use crate::bios::rom_font::CELL_HEIGHT;
pub(crate) use crate::bios::rom_font::font;

/// The 16 colours of the text attribute, as 0x00RRGGBB (the VGA's default
/// palette and DAC).
pub(crate) const COLORS:[u32;16]=[0x000000,0x0000aa,0x00aa00,0x00aaaa,0xaa0000,0xaa00aa,0xaa5500,0xaaaaaa,
    0x555555,0x5555ff,0x55ff55,0x55ffff,0xff5555,0xff55ff,0xffff55,0xffffff];

/// The cursor lines on a 16-line cell for the BIOS shape at 0040:0060
/// (start, end), or None when the shape hides it. A shape within 8 lines is
/// a CGA one, which the VGA BIOS scales: 6-7, the BIOS default, becomes the
/// VGA's 13-14 underline.
pub(crate) fn cursor_lines(start:u8,end:u8)->Option<(u32,u32)>{
    if start&0x20!=0||start&0x1f>end&0x1f{return None;}
    let (start,end)=(u32::from(start&0x1f),u32::from(end&0x1f));
    if end>=8{return Some((start.min(15),end.min(15)));}
    let scale=|line:u32|if line==0{0}else{line*2+1};
    Some((scale(start),if end==7{14}else{scale(end)}))
}

/// The text page as RGB pixels: (width, height, pixels). `cells` holds the
/// character/attribute pairs of `columns` columns; `cursor` is (row, column,
/// first line, last line) when it is to be drawn. Attribute bit 7 (blink,
/// the VGA default) is not drawn: the background takes bits 4-6 only.
pub(crate) fn text_pixels(cells:&[u8],columns:u32,font:&[u8],cursor:Option<(u32,u32,u32,u32)>)->(usize,usize,Vec<u32>){
    text_pixels_vga(cells,columns,font,cursor,CELL_WIDTH,CELL_HEIGHT,false,&COLORS,0,0)
}

pub(crate) fn text_pixels_vga(cells:&[u8],columns:u32,font:&[u8],cursor:Option<(u32,u32,u32,u32)>,cell_width:usize,cell_height:usize,bright_bg:bool,palette:&[u32;16],pan_x:usize,pan_y:usize)->(usize,usize,Vec<u32>){
    let cols=columns.max(1) as usize;
    let rows=(cells.len()/(cols*2)) as u32;
    text_pixels_vga_panned(cells,cols,columns,rows,font,cursor,cell_width,cell_height,bright_bg,palette,pan_x,pan_y)
}

/// Render a VGA text grid with optional extra right column / bottom row cells
/// so horizontal (`pan_x`) and vertical (`pan_y`) pixel panning reveal the real
/// next column/row from VRAM instead of clamping the edge.
pub(crate) fn text_pixels_vga_panned(cells:&[u8],fetch_cols:usize,visible_cols:u32,visible_rows:u32,font:&[u8],cursor:Option<(u32,u32,u32,u32)>,cell_width:usize,cell_height:usize,bright_bg:bool,palette:&[u32;16],pan_x:usize,pan_y:usize)->(usize,usize,Vec<u32>){
    let fetch_cols=fetch_cols.max(1);
    let fetch_rows=cells.len()/(fetch_cols*2);
    let vis_cols=visible_cols.max(1) as usize;
    let vis_rows=visible_rows as usize;
    let (full_w,full_h)=(fetch_cols*cell_width,fetch_rows*cell_height);
    let (out_w,out_h)=(vis_cols*cell_width,vis_rows*cell_height);
    let bg_mask=if bright_bg{15}else{7};
    let mut full=vec![0u32;full_w*full_h];
    for row in 0..fetch_rows{for column in 0..fetch_cols{
        let at=(row*fetch_cols+column)*2;
        let (ch,attr)=(usize::from(cells[at]),cells[at+1]);
        let (fg,bg)=(palette[usize::from(attr&15)],palette[usize::from((attr>>4)&bg_mask)]);
        let under=cursor.filter(|c|(c.0 as usize,c.1 as usize)==(row,column));
        let line_graphics=(0xc0..=0xdf).contains(&ch);
        for y in 0..cell_height{
            let bits=font.get(ch*CELL_HEIGHT+y).copied().unwrap_or(0);
            let solid=under.is_some_and(|c|(c.2 as usize..=c.3 as usize).contains(&y));
            let line=&mut full[(row*cell_height+y)*full_w+column*cell_width..][..cell_width];
            for (x,p) in line.iter_mut().enumerate(){
                let lit=if x<8{bits&(0x80>>x)!=0}else{line_graphics&&bits&1!=0};
                *p=if solid||lit{fg}else{bg};
            }
        }
    }}
    let pixels=if pan_x==0&&pan_y==0&&full_w==out_w&&full_h==out_h{
        full
    }else if full_w>0&&full_h>0&&out_w>0&&out_h>0{
        let mut cropped=vec![0u32;out_w*out_h];
        for y in 0..out_h{
            let sy=(y+pan_y).min(full_h-1);
            for x in 0..out_w{
                let sx=(x+pan_x).min(full_w-1);
                cropped[y*out_w+x]=full[sy*full_w+sx];
            }
        }
        cropped
    }else{
        vec![0u32;out_w*out_h]
    };
    let (width,height)=(out_w,out_h);
    if vis_cols<=40{
        let mut wide=Vec::with_capacity(pixels.len()*2);
        for p in pixels{wide.push(p);wide.push(p);}
        return (width*2,height,wide);
    }
    (width,height,pixels)
}


/// Compose text scanout in physical CRTC scanlines. The glyph renderer works
/// in logical rows; CRTC 09h bit 7 repeats each row twice. Line Compare is
/// expressed in physical scanlines and the address resets on the following
/// scanline, even when the comparison occurs halfway through a repeated row.
pub(crate) fn compose_text_scanout(
    top:(usize,usize,Vec<u32>),
    bottom:Option<(usize,usize,Vec<u32>)>,
    double_scan:bool,
    split_y:usize,
)->(usize,usize,Vec<u32>){
    let (width,height,mut pixels)=top;
    let repeat=if double_scan{2}else{1};
    let physical_height=height*repeat;
    let split=split_y.min(physical_height);
    let bottom=bottom.filter(|(w,h,_)|*w==width&&*h*repeat>=physical_height-split);
    if !double_scan{
        if let Some((_,_,lower))=bottom{
            pixels[split*width..].copy_from_slice(&lower[..(height-split)*width]);
        }
        return (width,height,pixels);
    }
    let mut output=Vec::with_capacity(width*physical_height);
    for y in 0..physical_height{
        let (source,row)=match bottom.as_ref(){
            Some((_,_,lower)) if y>=split=>(lower,(y-split)/repeat),
            _=>(&pixels,y/repeat),
        };
        output.extend_from_slice(&source[row*width..(row+1)*width]);
    }
    (width,physical_height,output)
}
