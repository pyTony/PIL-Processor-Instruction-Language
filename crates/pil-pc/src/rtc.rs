//! Session-local CMOS clock. Calendar-year writes never change the host clock.
//! INT 1Ah AH=03h/05h set its time and date the same way. Other RTC writes:
//! The SET bit of status register B freezes the clock registers: writes
//! while it is set are staged and take effect together when it is cleared,
//! as an OS's clock program sets the time. Status A rate selection (RS 0..15),
//! Status B PIE/AIE/UIE/SQWE, Status C (IRQF/PF/AF/UF, read-to-clear), and slave PIC
//! IRQ8 are modelled for BCD 24-hour mode; binary, 12-hour, and DSE
//! modes remain unsupported.
use std::time::{SystemTime,UNIX_EPOCH};
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Rtc{
    // Raw seconds, minutes and hours alarm bytes, including wildcard bits.
    alarm:[u8;3],
    adjust_seconds:i64,weekday_adjust:i64,
    /// Session-local setup RAM, initialized from POST values on first write.
    pub(crate) setup:Option<Box<[u8;48]>>,
    /// While status B's SET bit is on: the clock registers as frozen and
    /// written (second, minute, hour, weekday, day, month, year, century).
    frozen:Option<[u8;8]>,
    /// Status A's divider-chain reset (DV 11xb): Linux holds it around a
    /// clock write. The clock is not held for those few instructions.
    divider_reset:bool,
    /// Status A periodic rate selector (low 4 bits, default 6 = 1024 Hz).
    rate:u8,
    /// Status B interrupt/output enables: PIE (bit 6), AIE (bit 5), UIE (bit 4), SQWE (bit 3).
    pie:bool,
    aie:bool,
    uie:bool,
    sqwe:bool,
    /// Status C flags (bit 7 IRQF, bit 6 PF, bit 5 AF, bit 4 UF), cleared on read.
    status_c:u8,
    /// True while the RTC IRQ pin is asserted; C reads or disabled enables release it.
    irq_raised:bool,
    periodic_edge:Option<u64>,
    update_edge:Option<u64>,
    /// Last checked RTC second (`now_secs + adjust_seconds`) for alarm matching.
    alarm_checked_second:Option<i64>,
    /// PIT-clock deadline; checking it needs no wide arithmetic.
    next_event:Option<u64>,
    probe_ticks:u64}
impl Default for Rtc{
    fn default()->Self{
        Self{
            alarm:[0;3],adjust_seconds:0,weekday_adjust:0,setup:None,frozen:None,divider_reset:false,
            rate:6,pie:false,aie:false,uie:false,sqwe:false,status_c:0,irq_raised:false,
            periodic_edge:None,update_edge:None,alarm_checked_second:None,next_event:None,probe_ticks:0,
        }
    }
}
impl Rtc {
    pub(crate) fn save_state<W:std::io::Write>(&self,w:&mut pil_cpu::savestate::Writer<W>)->Result<(),String>{
        w.write_raw(&self.alarm)?;
        w.write_i64(self.adjust_seconds)?;w.write_i64(self.weekday_adjust)?;
        match &self.setup{None=>w.write_bool(false)?,Some(s)=>{w.write_bool(true)?;w.write_raw(s.as_ref())?;}}
        match self.frozen{None=>w.write_bool(false)?,Some(f)=>{w.write_bool(true)?;w.write_raw(&f)?;}}
        w.write_bool(self.divider_reset)?;w.write_u8(self.rate)?;
        w.write_bool(self.pie)?;w.write_bool(self.aie)?;w.write_bool(self.uie)?;w.write_bool(self.sqwe)?;
        w.write_u8(self.status_c)?;w.write_bool(self.irq_raised)?;
        w.write_opt_u64(self.periodic_edge)?;w.write_opt_u64(self.update_edge)?;
        match self.alarm_checked_second{None=>w.write_bool(false)?,Some(s)=>{w.write_bool(true)?;w.write_i64(s)?;}}
        w.write_opt_u64(self.next_event)?;w.write_u64(self.probe_ticks)
    }
    pub(crate) fn load_state<R:std::io::Read>(r:&mut pil_cpu::savestate::Reader<R>)->Result<Self,String>{
        let mut alarm=[0u8;3];r.read_raw(&mut alarm)?;
        let adjust_seconds=r.read_i64()?;let weekday_adjust=r.read_i64()?;
        let setup=if r.read_bool()?{let mut s=[0u8;48];r.read_raw(&mut s)?;Some(Box::new(s))}else{None};
        let frozen=if r.read_bool()?{let mut f=[0u8;8];r.read_raw(&mut f)?;Some(f)}else{None};
        let divider_reset=r.read_bool()?;let rate=r.read_u8()?;
        let pie=r.read_bool()?;let aie=r.read_bool()?;let uie=r.read_bool()?;let sqwe=r.read_bool()?;
        let status_c=r.read_u8()?;let irq_raised=r.read_bool()?;
        let periodic_edge=r.read_opt_u64()?;let update_edge=r.read_opt_u64()?;
        let alarm_checked_second=if r.read_bool()?{Some(r.read_i64()?)}else{None};
        let next_event=r.read_opt_u64()?;let probe_ticks=r.read_u64()?;
        Ok(Self{alarm,adjust_seconds,weekday_adjust,setup,frozen,divider_reset,rate,pie,aie,uie,sqwe,status_c,irq_raised,periodic_edge,update_edge,alarm_checked_second,next_event,probe_ticks})
    }
}
/// The position of a clock register in a frozen set.
fn slot(index:u8)->Option<usize>{Some(match index{0=>0,2=>1,4=>2,6=>3,7=>4,8=>5,9=>6,0x32=>7,_=>return None})}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Date{year:i64,month:i64,day:i64,weekday:i64,seconds:i64}
// Gregorian civil-date conversion, with signed days relative to 1970-01-01.
fn civil(days:i64)->(i64,i64,i64){
    let z=days+719_468;let era=z.div_euclid(146_097);let doe=z-era*146_097;
    let yoe=(doe-doe/1460+doe/36_524-doe/146_096)/365;let doy=doe-(365*yoe+yoe/4-yoe/100);
    let mp=(5*doy+2)/153;let day=doy-(153*mp+2)/5+1;let month=if mp<10{mp+3}else{mp-9};
    (yoe+era*400+i64::from(month<=2),month,day)
}
fn days(year:i64,month:i64,day:i64)->i64{
    let y=year-i64::from(month<=2);let era=y.div_euclid(400);let yoe=y-era*400;
    let doy=(153*(if month>2{month-3}else{month+9})+2)/5+day-1;
    era*146_097+yoe*365+yoe/4-yoe/100+doy-719_468
}
fn valid(year:i64,month:i64,day:i64)->bool{
    let leap=year%4==0&&(year%100!=0||year%400==0);
    let limit=match month{1|3|5|7|8|10|12=>31,4|6|9|11=>30,2 if leap=>29,2=>28,_=>0};
    (1..=9999).contains(&year)&&day>=1&&day<=limit
}
fn bcd(value:u8)->Option<i64>{(value&15<10&&value>>4<10).then(||i64::from(value>>4)*10+i64::from(value&15))}
fn base(offset:Option<i64>)->i64{
    match offset{Some(offset)=>SystemTime::now().duration_since(UNIX_EPOCH).map_or(0,|t|t.as_secs()as i64)+offset,None=>315_532_800}
}
/// DOS keeps its own date, advanced against the session's day counter.
pub fn dos_date(offset:Option<i64>,adjust_seconds:i64)->(u32,u32,u32,u32){
    dos_date_at(base(offset),adjust_seconds)
}
fn dos_date_at(now:i64,adjust_seconds:i64)->(u32,u32,u32,u32){
    let n=(now+adjust_seconds).div_euclid(86400);let(y,m,d)=civil(n);
    (y as u32,m as u32,d as u32,(n+4).rem_euclid(7)as u32)
}
impl Rtc{
    fn date_at(&self,base:i64)->Date{
        let seconds=base+self.adjust_seconds;let day_count=seconds.div_euclid(86400);
        let(year,month,day)=civil(day_count);
        Date{year,month,day,weekday:(day_count+4+self.weekday_adjust).rem_euclid(7)+1,seconds:seconds.rem_euclid(86400)}
    }
    /// BCD, 24-hour registers, with Sunday=1. Caller handles non-clock CMOS.
    pub fn read(&self,offset:Option<i64>,index:u8)->Option<u8>{
        if matches!(index,1|3|5){return Some(self.alarm[usize::from(index/2)]);}
        if let (Some(regs),Some(at))=(self.frozen,slot(index)){return Some(regs[at]);}
        let d=self.date_at(base(offset));let value=match index{0=>d.seconds%60,2=>d.seconds/60%60,4=>d.seconds/3600,6=>d.weekday,7=>d.day,8=>d.month,9=>d.year%100,0x32=>d.year/100,_=>return None};
        Some(((value/10)<<4|value%10)as u8)
    }
    /// One coherent RTC sample, in BCD: century, year, month, day, hour, minute, second.
    pub fn bios(&self,offset:Option<i64>)->[u8;7]{self.bios_at(base(offset))}
    fn bios_at(&self,now:i64)->[u8;7]{
        let d=self.date_at(now);
        [d.year/100,d.year%100,d.month,d.day,d.seconds/3600,d.seconds/60%60,d.seconds%60]
            .map(|v|((v/10)<<4|v%10)as u8)
    }
    fn write_year_at(&mut self,now:i64,index:u8,value:u8)->Result<(),String>{
        if value&15>9||value>>4>9{return Err(format!("CMOS year value {value:02X}h is not valid BCD"));}
        let d=self.date_at(now);let number=i64::from(value>>4)*10+i64::from(value&15);
        let year=match index{9=>d.year/100*100+number,0x32=>number*100+d.year%100,_=>return Err("not a CMOS year register".into())};
        if !valid(year,d.month,d.day){return Err(format!("CMOS date {year:04}-{:02}-{:02} is not valid",d.month,d.day));}
        let before=days(d.year,d.month,d.day);let after=days(year,d.month,d.day);
        self.adjust_seconds+=(after-before)*86400;self.weekday_adjust=(self.weekday_adjust+before-after).rem_euclid(7);self.alarm_checked_second=None;Ok(())
    }
    /// Periodic interrupt frequency in Hz for Status Register A rate `0..=15`.
    pub fn periodic_hz(rate:u8)->u32{
        match rate{0=>0,1=>256,2=>128,3..=15=>32_768u32>>(rate-1),_=>0}
    }
    /// Status register B: BCD, 24-hour; SET (7), PIE (6), AIE (5), UIE (4), SQWE (3).
    /// Status A: 32.768 kHz time base (DV 010b, or the reset written),
    /// selected rate `RS` (`0..=15`, default 6 = 1024 Hz); UIP stays clear.
    pub fn status_a(&self)->u8{(if self.divider_reset{0x60}else{0x20})|(self.rate&0x0f)}
    pub fn status_b(&self)->u8{
        0x02|if self.frozen.is_some(){0x80}else{0}
            |if self.pie{0x40}else{0}
            |if self.aie{0x20}else{0}
            |if self.uie{0x10}else{0}
            |if self.sqwe{0x08}else{0}
    }
    /// Non-destructive Status Register C value (`IRQF` bit 7, `PF` bit 6, `AF` bit 5, `UF` bit 4).
    pub fn status_c(&self)->u8{self.status_c}
    pub fn diagnostic(&self)->(u8,u8,u8,bool){
        (self.status_a(),self.status_b(),self.status_c(),self.irq_raised)
    }
    /// Read Status Register C and clear all interrupt flags (MC146818 read-to-clear).
    pub fn read_status_c(&mut self)->u8{
        let value=self.status_c;
        self.status_c=0;
        self.irq_raised=false;
        value
    }
    /// Read Status Register C, clear all interrupt flags, and withdraw any
    /// still-pending unacknowledged IRQ8 line latched in the slave PIC.
    pub fn acknowledge_status_c(&mut self,pic:&mut crate::ports::pic::Pair)->u8{
        let was_raised=self.irq_raised;
        let value=self.read_status_c();
        if was_raised{pic.lower_slave(0);}
        value
    }
    fn alarm_matches(&self,second_of_day:i64)->bool{
        let sec=second_of_day.rem_euclid(86400);
        let to_bcd=|v:i64|((v/10)<<4|v%10)as u8;
        let current=[to_bcd(sec%60),to_bcd(sec/60%60),to_bcd(sec/3600)];
        self.alarm.iter().zip(current).all(|(&a,c)|(a&0xc0)==0xc0||a==c)
    }
    /// INT 1Ah AH=06h: arm the BCD alarm registers and enable AIE while
    /// unmasking slave IR0 (IRQ8) and master cascade IR2. Returns `false`
    /// without changing state when the alarm is already enabled or the RTC
    /// is stopped.
    pub fn set_bios_alarm(&mut self,offset:Option<i64>,hour:u8,minute:u8,second:u8,pic:&mut crate::ports::pic::Pair)->bool{
        if self.aie||self.frozen.is_some()||self.divider_reset{return false;}
        self.alarm=[second,minute,hour];
        self.aie=true;
        self.alarm_checked_second=Some(base(offset)+self.adjust_seconds);
        self.next_event=None;
        self.update_irq(pic);
        pic.unmask_slave(0);
        true
    }
    /// INT 1Ah AH=07h: disable AIE and release IRQ8 if no other source keeps it active.
    pub fn reset_bios_alarm(&mut self,pic:&mut crate::ports::pic::Pair){
        self.aie=false;
        self.update_irq(pic);
    }
    /// Advance periodic/alarm/update flags from `pit_now` (or deterministic poll ticks)
    /// and raise slave PIC IR0 (IRQ8) once when `IRQF` becomes active.
    pub fn tick(&mut self,pit_now:Option<u64>,pic:&mut crate::ports::pic::Pair){
        self.tick_at(base(None),pit_now,pic);
    }
    /// Like `tick`, using the session's wall clock offset for alarm matching.
    pub fn tick_clock(&mut self,offset:Option<i64>,pit_now:Option<u64>,pic:&mut crate::ports::pic::Pair){
        self.tick_at(base(offset),pit_now,pic);
    }
    /// Advance periodic/alarm/update flags at wall-clock second `now_secs`.
    pub fn tick_at(&mut self,now_secs:i64,pit_now:Option<u64>,pic:&mut crate::ports::pic::Pair){
        const PIT_HZ:u128=1_193_182;
        if let Some(now)=pit_now{
            if self.next_event.is_some_and(|deadline|now<deadline){
                self.update_irq(pic);return;
            }
            let mut deadline=u64::MAX;
            if !self.divider_reset{
                let hz=Self::periodic_hz(self.rate);
                if hz!=0{
                    let edge=(u128::from(now)*u128::from(hz)/PIT_HZ)as u64;
                    if self.periodic_edge.is_some_and(|prev|prev!=edge){self.status_c|=0x40;}
                    self.periodic_edge=Some(edge);
                    deadline=(((u128::from(edge)+1)*PIT_HZ).div_ceil(u128::from(hz)))
                        .min(u128::from(u64::MAX))as u64;
                }
                if self.frozen.is_none(){
                    let sec=now/1_193_182;
                    if self.update_edge.is_some_and(|prev|prev!=sec){self.status_c|=0x10;}
                    self.update_edge=Some(sec);
                    let wall=now_secs+self.adjust_seconds;
                    match self.alarm_checked_second{
                        None=>{self.alarm_checked_second=Some(wall);},
                        Some(prev) if wall>prev=>{
                            let start=prev.saturating_add(1).max(wall.saturating_sub(59));
                            for s in start..=wall{
                                if self.alarm_matches(s){self.status_c|=0x20;break;}
                            }
                            self.alarm_checked_second=Some(wall);
                        },
                        Some(prev) if wall<prev=>{self.alarm_checked_second=Some(wall);},
                        _=>{},
                    }
                    deadline=deadline.min(sec.saturating_add(1).saturating_mul(1_193_182));
                }
            }
            self.next_event=Some(deadline);
        }else if !self.divider_reset&&(self.pie||self.aie||self.uie){
            self.probe_ticks=self.probe_ticks.wrapping_add(1);
            if self.pie{
                let hz=Self::periodic_hz(self.rate);
                if hz!=0{
                    let period=u64::from((1024/hz).max(1));
                    if self.probe_ticks%period==0{self.status_c|=0x40;}
                }
            }
            if self.frozen.is_none()&&self.probe_ticks%1024==0{
                if self.uie{self.status_c|=0x10;}
                if self.aie&&self.alarm_matches(now_secs+self.adjust_seconds){self.status_c|=0x20;}
            }
        }
        self.update_irq(pic);
    }
    /// Clear interrupt enables, pending status flags and staging state on BIOS
    /// reboot while preserving the battery-backed clock offset and setup RAM.
    pub fn reset_irqs(&mut self){
        self.frozen=None;
        self.divider_reset=false;
        self.rate=6;
        self.pie=false;
        self.aie=false;
        self.uie=false;
        self.sqwe=false;
        self.status_c=0;
        self.irq_raised=false;
        self.periodic_edge=None;
        self.update_edge=None;
        self.alarm_checked_second=None;
        self.next_event=None;
        self.probe_ticks=0;
    }
    /// Recompute the IRQ pin after changing enables, without advancing time.
    pub fn update_irq(&mut self,pic:&mut crate::ports::pic::Pair){
        let active=(self.status_c&0x40!=0&&self.pie)
            ||(self.status_c&0x20!=0&&self.aie)
            ||(self.status_c&0x10!=0&&self.uie);
        if active{
            self.status_c|=0x80;
            if !self.irq_raised{
                self.irq_raised=true;
                pic.raise_slave(0);
            }
        }else{
            self.status_c&=!0x80;
            if self.irq_raised{
                self.irq_raised=false;
                pic.lower_slave(0);
            }
        }
    }
    /// A CPU write to a clock register or status A/B (other CMOS registers
    /// are the caller's). Nothing changes when the write is refused.
    pub fn write(&mut self,offset:Option<i64>,index:u8,value:u8)->Result<(),String>{self.write_at(base(offset),index,value)}
    fn write_at(&mut self,now:i64,index:u8,value:u8)->Result<(),String>{
        if matches!(index,1|3|5){
            self.alarm[usize::from(index/2)]=value;
            return Ok(());
        }
        if index==0x0a{
            // Divider normal (010b) or held in reset (11xb), any RS rate 0..=15.
            if !matches!(value>>4&7,2|6|7){return Err(format!("CMOS status A value {value:02X}h is not modelled (32.768 kHz base only)"));}
            let rate=value&0x0f;
            if self.divider_reset!=(value>>4&7!=2){self.periodic_edge=None;self.update_edge=None;self.alarm_checked_second=None;}
            self.divider_reset=value>>4&7!=2;
            if self.rate!=rate{self.rate=rate;self.periodic_edge=None;}
            self.next_event=None;
            return Ok(());
        }
        if index==0x0b{
            if value&0x05!=0||value&0x02==0{return Err(format!("CMOS status B value {value:02X}h is not modelled (BCD, 24-hour; SET/PIE/AIE/UIE/SQWE only)"));}
            let pie=value&0x40!=0;let aie=value&0x20!=0;let uie=value&0x10!=0&&value&0x80==0;let sqwe=value&0x08!=0;
            let mut next=self.clone();
            next.pie=pie;next.aie=aie;next.uie=uie;next.sqwe=sqwe;
            next.next_event=None;
            if self.frozen.is_some()!=(value&0x80!=0){next.update_edge=None;next.alarm_checked_second=None;}
            match(value&0x80!=0,next.frozen){
                (true,None)=>{let d=next.date_at(now);let b=next.bios_at(now);next.frozen=Some([b[6],b[5],b[4],d.weekday as u8,b[3],b[2],b[1],b[0]]);},
                (false,Some(regs))=>{next.frozen=None;next.commit(now,regs)?;},
                _=>{},
            }
            *self=next;
            return Ok(());
        }
        let at=slot(index).ok_or_else(||format!("CMOS write to register {index:02x}h is not modelled"))?;
        if let Some(regs)=self.frozen.as_mut(){regs[at]=value;return Ok(());}
        if matches!(index,9|0x32){return self.write_year_at(now,index,value);}
        // Outside SET a write takes effect at once, the other fields kept.
        let d=self.date_at(now);let b=self.bios_at(now);
        let mut regs=[b[6],b[5],b[4],d.weekday as u8,b[3],b[2],b[1],b[0]];regs[at]=value;
        let mut next=self.clone();next.commit(now,regs)?;*self=next;Ok(())
    }
    fn commit(&mut self,now:i64,r:[u8;8])->Result<(),String>{
        let weekday=bcd(r[3]).filter(|w|(1..=7).contains(w)).ok_or_else(||format!("RTC weekday {:02X}h is not 1-7",r[3]))?;
        self.set_bios_date_at(now,r[7],r[6],r[5],r[4])?;
        self.set_bios_time_at(now,r[2],r[1],r[0])?;
        let day_count=(now+self.adjust_seconds).div_euclid(86400);
        self.weekday_adjust=(weekday-1-(day_count+4)).rem_euclid(7);Ok(())
    }
    /// INT 1Ah AH=03h: set the RTC's time of day (BCD hour, minute, second)
    /// and keep its date; the session-local clock then runs on from there.
    /// DOS's own clock and the BIOS tick count are separate and unchanged.
    pub fn set_bios_time(&mut self,offset:Option<i64>,hour:u8,minute:u8,second:u8)->Result<(),String>{self.set_bios_time_at(base(offset),hour,minute,second)}
    fn set_bios_time_at(&mut self,now:i64,hour:u8,minute:u8,second:u8)->Result<(),String>{
        let [h,m,s]=[hour,minute,second].map(bcd);
        match (h,m,s){(Some(h),Some(m),Some(s)) if h<24&&m<60&&s<60=>{
            let d=self.date_at(now);self.adjust_seconds+=(h*60+m)*60+s-d.seconds;self.alarm_checked_second=None;Ok(())
        },_=>Err(format!("RTC time {hour:02X}:{minute:02X}:{second:02X} is not a valid BCD time"))}
    }
    /// INT 1Ah AH=05h: set the RTC's date (BCD century, year, month, day)
    /// and keep its time of day; the day of the week follows the new date.
    pub fn set_bios_date(&mut self,offset:Option<i64>,century:u8,year:u8,month:u8,day:u8)->Result<(),String>{self.set_bios_date_at(base(offset),century,year,month,day)}
    fn set_bios_date_at(&mut self,now:i64,century:u8,year:u8,month:u8,day:u8)->Result<(),String>{
        let [c,y,m,dd]=[century,year,month,day].map(bcd);
        let (Some(c),Some(y),Some(m),Some(dd))=(c,y,m,dd) else{return Err(format!("RTC date {century:02X}{year:02X}-{month:02X}-{day:02X} is not valid BCD"));};
        if !valid(c*100+y,m,dd){return Err(format!("RTC date {century:02X}{year:02X}-{month:02X}-{day:02X} is not a valid date"));}
        let d=self.date_at(now);
        self.adjust_seconds+=(days(c*100+y,m,dd)-days(d.year,d.month,d.day))*86400;self.weekday_adjust=0;self.alarm_checked_second=None;Ok(())
    }
    /// Today's month and day in `year` (28 February for 29 February in a
    /// common year), for a clock that runs in another year.
    pub fn date_in_year(&self,offset:Option<i64>,year:u32)->(u32,u32,u32){self.date_in_year_at(base(offset),year)}
    fn date_in_year_at(&self,now:i64,year:u32)->(u32,u32,u32){
        let d=self.date_at(now);let year=i64::from(year);
        let day=if valid(year,d.month,d.day){d.day}else{d.day-1};
        (year as u32,d.month as u32,day as u32)
    }
    /// Set the RTC and DOS calendar date, preserving their time of day.
    pub fn set_dos_date(&mut self,offset:Option<i64>,adjust:i64,year:u32,month:u32,day:u32)->i64{
        let now=base(offset);let d=self.date_at(now);let before=days(d.year,d.month,d.day);let after=days(i64::from(year),i64::from(month),i64::from(day));
        self.adjust_seconds+=(after-before)*86400;self.weekday_adjust=0;self.alarm_checked_second=None;
        adjust+(after-(now+adjust).div_euclid(86400))*86400
    }
    pub fn set_dos_time(&mut self,offset:Option<i64>,adjust:i64,seconds:u32)->i64{
        let now=base(offset);let d=self.date_at(now);self.adjust_seconds+=i64::from(seconds)-d.seconds;self.alarm_checked_second=None;
        adjust+i64::from(seconds)-(now+adjust).rem_euclid(86400)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn deadlines_skip_early_samples_and_follow_rate_and_divider_writes(){
        let mut r=Rtc::default();let mut pic=crate::ports::pic::Pair::default();
        r.tick(Some(0),&mut pic);
        assert_eq!(r.next_event,Some(1166));
        let before=r.clone();
        for now in [1,100,1165]{r.tick(Some(now),&mut pic);assert_eq!(r,before);}
        r.tick(Some(1166),&mut pic);assert_eq!(r.status_c(),0x40);
        assert_eq!(r.next_event,Some(2331));
        r.read_status_c();
        r.write_at(0,0x0a,0x2f).unwrap();r.tick(Some(1166),&mut pic);
        assert_eq!(r.next_event,Some(596591));
        r.tick(Some(596590),&mut pic);assert_eq!(r.status_c(),0);
        r.tick(Some(596591),&mut pic);assert_eq!(r.status_c(),0x40);
        r.write_at(0,0x0a,0x6f).unwrap();r.read_status_c();r.tick(Some(1_193_182),&mut pic);
        assert_eq!(r.status_c(),0);assert_eq!(r.next_event,Some(u64::MAX));
        r.write_at(0,0x0a,0x2f).unwrap();r.tick(Some(2_386_364),&mut pic);
        assert_eq!(r.status_c(),0,"reset interval must not become an event on resume");
        r.tick(Some(2_982_955),&mut pic);assert_eq!(r.status_c(),0x40);
    }
    #[test]fn enabling_latched_flags_asserts_irq_and_disabling_releases_it(){
        let mut r=Rtc::default();let mut pic=crate::ports::pic::Pair::default();
        r.tick(Some(0),&mut pic);r.tick(Some(1_193_182),&mut pic);
        assert_eq!(r.status_c(),0x50);assert!(!pic.slave_ready(0));
        r.write_at(0,0x0b,0x12).unwrap();r.update_irq(&mut pic);
        assert_eq!(r.status_c(),0xd0);assert!(pic.slave_ready(0));
        r.write_at(0,0x0b,0x02).unwrap();r.update_irq(&mut pic);
        assert_eq!(r.status_c(),0x50,"disabling UIE preserves UF/PF but clears IRQF");
        assert!(!pic.slave_ready(0));
        r.write_at(0,0x0b,0x92).unwrap();
        assert_eq!(r.status_b(),0x82,"SET clears UIE");
    }
    #[test]fn reading_status_c_while_masked_withdraws_pending_irq8(){
        const HZ:u64=1_193_182;
        let now=days(2026,12,25)*86400;
        let mut pic=crate::ports::pic::Pair::default();
        let mut r=Rtc::default();
        // Mask IRQ8 while PF latches at 8 Hz and PIE enables IRQ8.
        pic.write(0xa1,0x01).unwrap();
        r.write_at(now,0x0a,0x2d).unwrap();
        r.tick(Some(1),&mut pic);
        r.tick(Some(HZ/8+1),&mut pic);
        assert_eq!(r.status_c(),0x40);
        r.write_at(now,0x0b,0x42).unwrap();
        r.update_irq(&mut pic);
        assert_eq!(pic.diagnostic()[1].2&1,1);
        // Reading Status C clears status_c and withdraws slave IRR bit 0.
        assert_eq!(r.acknowledge_status_c(&mut pic),0xc0);
        assert_eq!(r.status_c(),0);
        assert_eq!(pic.diagnostic()[1].2&1,0);
        // Unmasking IRQ8 must not deliver a stale phantom interrupt.
        pic.write(0xa1,0x00).unwrap();
        assert!(!pic.slave_ready(0));
        // Crossing the next 8 Hz boundary raises IRQ8 cleanly.
        r.tick(Some(2*HZ/8+1),&mut pic);
        assert!(pic.slave_ready(0));
        // Reading Status C after acknowledge preserves slave ISR bit 0.
        pic.acknowledge_slave(0);
        assert_eq!(pic.diagnostic()[1].3&1,1);
        assert_eq!(r.acknowledge_status_c(&mut pic),0xc0);
        assert_eq!(pic.diagnostic()[1].3&1,1);
    }
    #[test]fn status_a_rates_pie_uie_and_status_c_drive_slave_irq8(){
        const HZ:u64=1_193_182;
        assert_eq!(Rtc::default().status_a(),0x26);
        for(rate,hz)in [(0,0),(1,256),(2,128),(3,8192),(6,1024),(10,64),(13,8),(15,2)]{assert_eq!(Rtc::periodic_hz(rate),hz,"rate {rate}");}
        let now=days(2026,12,10)*86400;
        let mut pic=crate::ports::pic::Pair::default();
        let mut r=Rtc::default();
        r.write_at(now,0x0a,0x2d).unwrap();r.write_at(now,0x0b,0x42).unwrap();
        assert_eq!((r.status_a(),r.status_b()),(0x2d,0x42));
        // The first sample only sets the reference edge.
        r.tick(Some(1),&mut pic);assert_eq!(r.status_c(),0);assert!(!pic.slave_ready(0));
        // Crossing an 8 Hz boundary sets IRQF|PF and raises slave IR0.
        r.tick(Some(HZ/8+1),&mut pic);assert_eq!(r.status_c(),0xc0);assert!(pic.slave_ready(0));
        pic.acknowledge_slave(0);pic.write(0xa0,0x20).unwrap();pic.write(0x20,0x20).unwrap();
        // Without a Status C read, later edges do not raise IRQ8 again.
        r.tick(Some(2*HZ/8+1),&mut pic);assert!(!pic.slave_ready(0));
        assert_eq!(r.read_status_c(),0xc0);assert_eq!(r.status_c(),0);
        r.tick(Some(3*HZ/8+1),&mut pic);assert_eq!(r.status_c(),0xc0);assert!(pic.slave_ready(0));
        // UIE only: a 1-second boundary sets IRQF|UF (PF is still latched, PIE off does not raise).
        let mut pic=crate::ports::pic::Pair::default();let mut u=Rtc::default();
        u.write_at(now,0x0b,0x12).unwrap();
        u.tick(Some(10),&mut pic);u.tick(Some(HZ/2),&mut pic);assert_eq!(u.status_c()&0x80,0);assert!(!pic.slave_ready(0));
        u.tick(Some(HZ+10),&mut pic);assert_eq!(u.status_c()&0x90,0x90);assert!(pic.slave_ready(0));
        // Rate 0 disables periodic flags; a divider reset pauses everything.
        let mut pic=crate::ports::pic::Pair::default();let mut z=Rtc::default();
        z.write_at(now,0x0a,0x20).unwrap();z.write_at(now,0x0b,0x42).unwrap();
        z.tick(Some(1),&mut pic);z.tick(Some(HZ),&mut pic);assert_eq!(z.status_c()&0xc0,0,"UF may latch, but no PF or IRQF");
        z.write_at(now,0x0a,0x6d).unwrap();assert_eq!(z.status_a(),0x6d);
        z.read_status_c();
        z.tick(Some(2*HZ),&mut pic);z.tick(Some(3*HZ),&mut pic);assert_eq!(z.status_c(),0);assert!(!pic.slave_ready(0));
        // Clockless sessions: PIE at 8 Hz flags every 128 polls.
        let mut pic=crate::ports::pic::Pair::default();let mut c=Rtc::default();
        c.write_at(now,0x0a,0x2d).unwrap();c.write_at(now,0x0b,0x42).unwrap();
        for _ in 0..127{c.tick(None,&mut pic);}assert_eq!(c.status_c(),0);
        c.tick(None,&mut pic);assert_eq!(c.status_c(),0xc0);assert!(pic.slave_ready(0));
    }
    #[test]fn a_clock_in_another_year_keeps_the_month_day_and_time(){
        let mut r=Rtc::default();
        let now=days(2026,11,23)*86400+3600;
        let (y,m,d)=r.date_in_year_at(now,1993);assert_eq!((y,m,d),(1993,11,23));
        let before=r.date_at(now);
        r.adjust_seconds+=(days(1993,11,23)-days(2026,11,23))*86400;
        assert_eq!(r.bios_at(now),[0x19,0x93,0x11,0x23,0x01,0,0]);
        assert_eq!(r.date_at(now).seconds,before.seconds);
        let leap=days(2024,2,29)*86400;assert_eq!(Rtc::default().date_in_year_at(leap,1993),(1993,2,28));
    }
    #[test]fn bios_snapshot_rolls_over_the_whole_date_at_midnight(){
        let r=Rtc::default();let last=days(2024,2,29)*86400+86399;
        assert_eq!(r.bios_at(last),[0x20,0x24,0x02,0x29,0x23,0x59,0x59]);
        assert_eq!(r.bios_at(last+1),[0x20,0x24,0x03,0x01,0,0,0]);
        assert_eq!(r.bios_at(days(1999,12,31)*86400+86400),[0x20,0,1,1,0,0,0]);
    }
    #[test]fn bios_time_and_date_sets_move_only_the_rtc_fields_they_name(){
        let now=days(2026,11,16)*86400+12345;let mut r=Rtc::default();
        r.set_bios_time_at(now,0x23,0x59,0x59).unwrap();
        assert_eq!(r.bios_at(now),[0x20,0x26,0x11,0x16,0x23,0x59,0x59]);
        assert_eq!(r.bios_at(now+1),[0x20,0x26,0x11,0x17,0,0,0],"the date rolls over a second later");
        r.set_bios_date_at(now,0x19,0x99,0x12,0x31).unwrap();
        assert_eq!(r.bios_at(now),[0x19,0x99,0x12,0x31,0x23,0x59,0x59]);
        assert_eq!(r.bios_at(now+1),[0x20,0,1,1,0,0,0]);
        assert_eq!(r.date_at(now).weekday,6,"31 December 1999 was a Friday (Sunday=1)");
        let old=r.clone();
        assert!(r.set_bios_time_at(now,0x24,0,0).is_err());assert!(r.set_bios_time_at(now,0x1a,0,0).is_err());
        assert!(r.set_bios_date_at(now,0x20,0x25,0x02,0x29).is_err());assert!(r.set_bios_date_at(now,0x20,0x26,0x0a,1).is_err());
        assert_eq!(r,old);
    }
    #[test]fn the_set_bit_stages_clock_writes_until_it_is_cleared(){
        let now=days(2026,11,23)*86400+3600;let mut r=Rtc::default();
        assert_eq!(r.status_b(),0x02);
        r.write_at(now,0x0b,0x82).unwrap();assert_eq!(r.status_b(),0x82);
        // A clock program writes field by field; 31 January passes through
        // 31 November without complaint while frozen.
        for (index,value) in [(0,0x30),(2,0x15),(4,0x10),(6,0x02),(7,0x31),(8,0x01),(9,0x94),(0x32,0x19)]{r.write_at(now,index,value).unwrap();}
        assert_eq!(r.read(None,7),Some(0x31));
        assert_eq!(r.bios_at(now+5),[0x20,0x26,0x11,0x23,0x01,0,5],"the clock keeps its time until SET clears");
        r.write_at(now,0x0b,0x02).unwrap();
        assert_eq!(r.bios_at(now),[0x19,0x94,0x01,0x31,0x10,0x15,0x30]);
        assert_eq!(r.bios_at(now+30),[0x19,0x94,0x01,0x31,0x10,0x16,0]);
        assert_eq!(r.date_at(now).weekday,2,"the weekday written (31 January 1994 was a Monday)");
        // An invalid date written under SET is refused when SET clears, and
        // the clock stays frozen as it was.
        r.write_at(now,0x0b,0x82).unwrap();r.write_at(now,7,0x30).unwrap();r.write_at(now,8,0x02).unwrap();
        let old=r.clone();assert!(r.write_at(now,0x0b,0x02).is_err());assert_eq!(r,old);
        // Binary or 12-hour mode remains unsupported.
        // Status A: the divider reset Linux writes around its update.
        r.write_at(now,0x0a,0x76).unwrap();assert_eq!(r.status_a(),0x66);
        r.write_at(now,0x0a,0x26).unwrap();assert_eq!(r.status_a(),0x26);
        for v in [0x06,0x46]{assert!(r.write_at(now,0x0a,v).is_err());}
        // Binary, 12-hour and DSE modes are not modelled.
        let mut q=Rtc::default();for v in [0x06,0x00,0x03]{assert!(q.write_at(now,0x0b,v).is_err());}
        // Outside SET a single field takes effect at once.
        q.write_at(now,2,0x45).unwrap();assert_eq!(q.bios_at(now)[5],0x45);
        assert!(q.write_at(now,0x0c,0).is_err());
    }
    #[test]fn calendar_year_writes_preserve_other_fields_and_advance_at_the_new_rate(){
        let now=days(2026,11,7)*86400+12345;let mut r=Rtc::default();let old=r.date_at(now);
        r.write_year_at(now,9,0x27).unwrap();let next=r.date_at(now);assert_eq!((next.year,next.month,next.day,next.weekday,next.seconds),(2027,old.month,old.day,old.weekday,old.seconds));
        assert_eq!(r.date_at(now+86400).day,8);r.write_year_at(now,9,0x26).unwrap();assert_eq!(r.date_at(now),old);
        r.write_year_at(now,0x32,0x19).unwrap();assert_eq!(r.date_at(now).year,1926);r.write_year_at(now,0x32,0x20).unwrap();assert_eq!(r.date_at(now),old);
        let old=r.clone();assert!(r.write_year_at(now,9,0xfa).is_err());assert_eq!(r,old);
        let leap=days(2024,2,29)*86400;let mut r=Rtc::default();assert!(r.write_year_at(leap,9,0x25).is_err());assert_eq!(r,Rtc::default());
    }
    #[test]fn dos_date_tracks_guest_midnight_and_setting_date_updates_weekday(){
        let now=days(2026,11,7)*86400+12*3600;
        let adjust=23*3600+59*60+59-12*3600;
        assert_eq!(dos_date_at(now,adjust),(2026,11,7,6));
        assert_eq!(dos_date_at(now+1,adjust),(2026,11,8,0));
        let mut r=Rtc::default();let adjust=r.set_dos_date(None,0,2026,11,8);
        assert_eq!(dos_date(None,adjust),(2026,11,8,0));assert_eq!(r.read(None,6),Some(1));
    }
    #[test]fn alarm_matches_exact_wildcards_catchup_and_reset(){
        const HZ:u64=1_193_182;
        let now=days(2026,12,26)*86400+12*3600+34*60+50;
        let mut pic=crate::ports::pic::Pair::default();
        pic.write(0xa1,0xff).unwrap();
        pic.write(0x21,0xff).unwrap();
        let mut r=Rtc::default();
        // Exact alarm at 12:34:55 (BCD).
        r.write_at(now,1,0x55).unwrap();
        r.write_at(now,3,0x34).unwrap();
        r.write_at(now,5,0x12).unwrap();
        r.write_at(now,0x0b,0x22).unwrap();
        assert_eq!(r.status_b(),0x22);
        r.tick_at(now,Some(0),&mut pic);
        assert_eq!(r.status_c(),0);
        // Missed-second catch-up: jump from :50 to :58, crossing :55.
        r.tick_at(now+8,Some(HZ),&mut pic);
        assert_eq!(r.status_c()&0xa0,0xa0);
        assert_eq!(pic.diagnostic()[1].2&1,1);
        // Resetting alarm clears AIE and lowers unacknowledged IRQ8.
        r.reset_bios_alarm(&mut pic);
        assert_eq!(r.status_b()&0x20,0);
        assert_eq!(r.status_c()&0x80,0);
        assert_eq!(pic.diagnostic()[1].2&1,0);
        r.read_status_c();
        // Wildcard alarm (C0h matches any hour/minute) triggers on second 00h.
        assert!(r.set_bios_alarm(None,0xc0,0xc0,0x00,&mut pic));
        r.alarm_checked_second=Some(now+8);
        assert_eq!(pic.diagnostic()[1].1&1,0);
        assert_eq!(pic.diagnostic()[0].1&4,0);
        // Advance clock directly from :58 to :01 of next minute (crossing :00).
        r.tick_at(now+11,Some(2*HZ),&mut pic);
        assert_eq!(r.status_c()&0xa0,0xa0);
        assert!(pic.slave_ready(0));
        // Second set_bios_alarm fails while AIE is set without overwriting alarm bytes.
        assert!(!r.set_bios_alarm(None,0x01,0x02,0x03,&mut pic));
        assert_eq!([r.read(None,1),r.read(None,3),r.read(None,5)],[Some(0x00),Some(0xc0),Some(0xc0)]);
    }
}
