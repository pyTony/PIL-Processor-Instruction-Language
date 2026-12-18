//! Rust rendering of backend-neutral PIL dataflow idioms.
use crate::Program;

pub fn carry_window(p:&Program,at:usize)->Option<String>{
    let crate::pil_opt::CarryWindow{partial,wide,result,cf,a,b,carry,width:w,op}=crate::pil_opt::carry_window(p,at)?;
    let method=match op{crate::pil_opt::CarryOp::Add=>"add",crate::pil_opt::CarryOp::Sub=>"sub"};
    Some(format!("\
let v{partial}:u64=v{a}.wrapping_{method}(v{b}) & {mask}u64;\n\
let (carry_p{wide},carry_a{wide})=(v{a} as u{w}).overflowing_{method}(v{b} as u{w});\n\
let (carry_r{wide},carry_b{wide})=carry_p{wide}.overflowing_{method}(v{carry} as u{w});\n\
let v{result}:u64=carry_r{wide} as u64;\n\
let v{cf}:u64=u64::from(carry_a{wide}|carry_b{wide});\n\
let v{wide}:u64=v{result}|(v{cf}<<{w});\n",mask=crate::mask(w+1)))
}
