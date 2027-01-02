unit pilbrow;

{
  Freestanding Windows 95 OSR2-compatible GUI client for the PIL local
  host-rendered browser bridge (programs/local_browser/host_browser.py).

  Compiled as a standalone unit (no FPC RTL) and linked directly with ld:
    fpc -O2 -Cn pilbrow.pas
    ld --subsystem windows:4.0 -e _WinMainCRTStartup -s pilbrow.o libimppilbrow.a -o pilbrow.exe

  Imports only Windows 95 baseline APIs from kernel32, user32, gdi32, wsock32.
}

interface

implementation

const
  OP_HELLO  = 1;
  OP_RESIZE = 2;
  OP_NAV    = 3;
  OP_ACTION = 4;
  OP_MOUSE  = 5;
  OP_KEY    = 6;

  OP_SCROLL        = 10;
  OP_TILE          = 11;
  OP_FILL          = 12;
  OP_COMMIT        = 13;
  OP_META          = 14;
  OP_OVERLAY       = 15;
  OP_OVERLAY_CLEAR = 16;

  HELLO_FLAG_OVERLAY = 1;

  DINE_ESC_QUERY_OVERLAY = $5049;
  DINE_ESC_UPLOAD_VRAM   = $504A;
  DINE_ESC_SET_OVERLAY   = $504B;
  DINE_ESC_CLEAR_OVERLAY = $504C;
  DINE_FEAT_OVERLAY      = $20;
  OV_CHUNK_MAX           = 32752;
  OV_BUF_MAX             = 262144;
  OV_KEYED_I420 = $81;
  OV_COLORKEY = $00FF00FF; { RGB magenta, exactly representable in RGB565 }
  OV_MIN_VRAM            = 131072;

  TOOLBAR_H = 28;
  TILE_MAX  = 64 * 64 * 3;
  META_MAX  = 512;

  IDC_BACK   = 101;
  IDC_FWD    = 102;
  IDC_RELOAD = 103;
  IDC_UP     = 104;
  IDC_DOWN   = 105;
  IDC_URL    = 106;
  IDC_GO     = 107;

  WM_CREATE       = $0001;
  WM_DESTROY      = $0002;
  WM_MOVE         = $0003;
  WM_SIZE         = $0005;
  WM_ACTIVATE     = $0006;
  WM_SETFOCUS     = $0007;
  WM_PAINT        = $000F;
  WM_ERASEBKGND   = $0014;
  WM_DISPLAYCHANGE = $007E;
  WM_KEYDOWN      = $0100;
  WM_KEYUP        = $0101;
  WM_CHAR         = $0102;
  WM_SYSKEYDOWN   = $0104;
  WM_COMMAND      = $0111;
  WM_MOUSEMOVE    = $0200;
  WM_LBUTTONDOWN  = $0201;
  WM_LBUTTONUP    = $0202;
  WM_RBUTTONDOWN  = $0204;
  WM_RBUTTONUP    = $0205;
  WM_MOUSEWHEEL   = $020A;
  WM_APP_FRAME    = $8001;
  WM_APP_META     = $8002;
  WM_APP_OVERLAY  = $8004;

  SM_CXSCREEN     = 0;
  SM_CYSCREEN     = 1;

  WS_OVERLAPPEDWINDOW = $00CF0000;
  WS_CHILD            = $40000000;
  WS_VISIBLE          = $10000000;
  WS_TABSTOP          = $00010000;
  WS_EX_CLIENTEDGE    = $00000200;
  ES_AUTOHSCROLL      = $0080;
  BS_PUSHBUTTON       = $0000;
  CW_USEDEFAULT       = LongInt($80000000);
  SW_SHOWNORMAL       = 1;
  CS_HREDRAW          = 2;
  CS_VREDRAW          = 1;
  COLOR_BTNFACE       = 15;
  IDC_ARROW           = 32512;
  DEFAULT_GUI_FONT    = 17;
  WM_SETFONT          = $0030;
  GWL_WNDPROC         = -4;
  BI_RGB              = 0;
  DIB_RGB_COLORS      = 0;
  SRCCOPY             = $00CC0020;

  GENERIC_READ        = LongWord($80000000);
  OPEN_EXISTING       = 3;
  FILE_SHARE_READ     = 1;
  INVALID_HANDLE_VAL  = LongWord($FFFFFFFF);

  AF_INET             = 2;
  SOCK_STREAM         = 1;
  IPPROTO_TCP         = 6;
  TCP_NODELAY         = 1;
  INVALID_SOCKET      = LongWord($FFFFFFFF);
  SOCKET_ERROR        = -1;
  INADDR_NONE         = LongWord($FFFFFFFF);

  HEAP_ZERO_MEMORY    = 8;

type
  PU32      = ^LongWord;
  THandle   = LongWord;
  THWnd     = LongWord;
  THDC      = LongWord;
  THBitmap  = LongWord;
  THModule  = LongWord;
  THCursor  = LongWord;
  THBrush   = LongWord;
  THFont    = LongWord;
  TSocket   = LongWord;
  TBool     = LongInt;
  TWParam   = LongWord;
  TLParam   = LongInt;
  TLResult  = LongInt;
  TWndProc  = function(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall;
  TThreadFn = function(param: Pointer): LongWord; stdcall;

  TPoint = record
    x, y: LongInt;
  end;

  TRect = record
    left, top, right, bottom: LongInt;
  end;

  TWndClassA = record
    style: LongWord;
    lpfnWndProc: TWndProc;
    cbClsExtra: LongInt;
    cbWndExtra: LongInt;
    hInstance: THModule;
    hIcon: THandle;
    hCursor: THCursor;
    hbrBackground: THBrush;
    lpszMenuName: PChar;
    lpszClassName: PChar;
  end;

  TMsg = record
    hwnd: THWnd;
    message: LongWord;
    wParam: TWParam;
    lParam: TLParam;
    time: LongWord;
    pt: TPoint;
  end;

  TPaintStruct = record
    hdc: THDC;
    fErase: TBool;
    rcPaint: TRect;
    fRestore: TBool;
    fIncUpdate: TBool;
    rgbReserved: array[0..31] of Byte;
  end;

  TBitmapInfoHeader = record
    biSize: LongWord;
    biWidth: LongInt;
    biHeight: LongInt;
    biPlanes: Word;
    biBitCount: Word;
    biCompression: LongWord;
    biSizeImage: LongWord;
    biXPelsPerMeter: LongInt;
    biYPelsPerMeter: LongInt;
    biClrUsed: LongWord;
    biClrImportant: LongWord;
  end;

  TBitmapInfo = record
    bmiHeader: TBitmapInfoHeader;
    bmiColors: array[0..3] of Byte;
  end;

  TCriticalSection = record
    DebugInfo: Pointer;
    LockCount: LongInt;
    RecursionCount: LongInt;
    OwningThread: THandle;
    LockSemaphore: THandle;
    SpinCount: LongWord;
  end;

  TSockAddrIn = record
    sin_family: Word;
    sin_port: Word;
    sin_addr: LongWord;
    sin_zero: array[0..7] of Byte;
  end;

  TWSAData = record
    wVersion: Word;
    wHighVersion: Word;
    szDescription: array[0..256] of Char;
    szSystemStatus: array[0..128] of Char;
    iMaxSockets: Word;
    iMaxUdpDg: Word;
    lpVendorInfo: PChar;
    pad: array[0..7] of Byte;
  end;

  TDineOvQuery = packed record
    vramSize: LongWord;
    freeOff: LongWord;
    features: LongWord;
  end;

  TDineOvDesc = packed record
    srcOff: LongWord;
    srcW: Word;
    srcH: Word;
    dstX: Word;
    dstY: Word;
    dstW: Word;
    dstH: Word;
    fmt: LongWord;
  end;

{ kernel32.dll }
procedure ExitProcess(code: LongWord); stdcall; external 'kernel32.dll' name 'ExitProcess';
function GetModuleHandleA(name: PChar): THModule; stdcall; external 'kernel32.dll' name 'GetModuleHandleA';
function GetCommandLineA: PChar; stdcall; external 'kernel32.dll' name 'GetCommandLineA';
function GetModuleFileNameA(hmod: THModule; buf: PChar; size: LongWord): LongWord; stdcall; external 'kernel32.dll' name 'GetModuleFileNameA';
function GetProcessHeap: THandle; stdcall; external 'kernel32.dll' name 'GetProcessHeap';
function HeapAlloc(heap: THandle; flags: LongWord; bytes: LongWord): Pointer; stdcall; external 'kernel32.dll' name 'HeapAlloc';
function HeapFree(heap: THandle; flags: LongWord; mem: Pointer): TBool; stdcall; external 'kernel32.dll' name 'HeapFree';
function CreateThread(attr: Pointer; stack: LongWord; fn: TThreadFn; param: Pointer; flags: LongWord; var tid: LongWord): THandle; stdcall; external 'kernel32.dll' name 'CreateThread';
function CloseHandle(h: THandle): TBool; stdcall; external 'kernel32.dll' name 'CloseHandle';
function GetTickCount: LongWord; stdcall; external 'kernel32.dll' name 'GetTickCount';
procedure Sleep(ms: LongWord); stdcall; external 'kernel32.dll' name 'Sleep';
procedure InitializeCriticalSection(var cs: TCriticalSection); stdcall; external 'kernel32.dll' name 'InitializeCriticalSection';
procedure DeleteCriticalSection(var cs: TCriticalSection); stdcall; external 'kernel32.dll' name 'DeleteCriticalSection';
procedure EnterCriticalSection(var cs: TCriticalSection); stdcall; external 'kernel32.dll' name 'EnterCriticalSection';
procedure LeaveCriticalSection(var cs: TCriticalSection); stdcall; external 'kernel32.dll' name 'LeaveCriticalSection';
function CreateFileA(name: PChar; access, share: LongWord; sa: Pointer; disp, flags: LongWord; tmpl: THandle): THandle; stdcall; external 'kernel32.dll' name 'CreateFileA';
function ReadFile(h: THandle; buf: Pointer; toRead: LongWord; var read: LongWord; ov: Pointer): TBool; stdcall; external 'kernel32.dll' name 'ReadFile';

{ user32.dll }
function RegisterClassA(var wc: TWndClassA): Word; stdcall; external 'user32.dll' name 'RegisterClassA';
function CreateWindowExA(exStyle: LongWord; cls, title: PChar; style: LongWord; x, y, w, h: LongInt; parent: THWnd; menu: THandle; inst: THModule; param: Pointer): THWnd; stdcall; external 'user32.dll' name 'CreateWindowExA';
function ShowWindow(hwnd: THWnd; cmd: LongInt): TBool; stdcall; external 'user32.dll' name 'ShowWindow';
function UpdateWindow(hwnd: THWnd): TBool; stdcall; external 'user32.dll' name 'UpdateWindow';
function GetMessageA(var msg: TMsg; hwnd: THWnd; mn, mx: LongWord): TBool; stdcall; external 'user32.dll' name 'GetMessageA';
function TranslateMessage(var msg: TMsg): TBool; stdcall; external 'user32.dll' name 'TranslateMessage';
function DispatchMessageA(var msg: TMsg): TLResult; stdcall; external 'user32.dll' name 'DispatchMessageA';
function DefWindowProcA(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall; external 'user32.dll' name 'DefWindowProcA';
procedure PostQuitMessage(code: LongInt); stdcall; external 'user32.dll' name 'PostQuitMessage';
function PostMessageA(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TBool; stdcall; external 'user32.dll' name 'PostMessageA';
function SendMessageA(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall; external 'user32.dll' name 'SendMessageA';
function GetClientRect(hwnd: THWnd; var r: TRect): TBool; stdcall; external 'user32.dll' name 'GetClientRect';
function MoveWindow(hwnd: THWnd; x, y, w, h: LongInt; repaint: TBool): TBool; stdcall; external 'user32.dll' name 'MoveWindow';
function GetDC(hwnd: THWnd): THDC; stdcall; external 'user32.dll' name 'GetDC';
function ReleaseDC(hwnd: THWnd; hdc: THDC): LongInt; stdcall; external 'user32.dll' name 'ReleaseDC';
function BeginPaint(hwnd: THWnd; var ps: TPaintStruct): THDC; stdcall; external 'user32.dll' name 'BeginPaint';
function EndPaint(hwnd: THWnd; var ps: TPaintStruct): TBool; stdcall; external 'user32.dll' name 'EndPaint';
function FillRect(dc: THDC; var r: TRect; brush: THBrush): LongInt; stdcall; external 'user32.dll' name 'FillRect';
function CreateSolidBrush(color: LongWord): THBrush; stdcall; external 'gdi32.dll' name 'CreateSolidBrush';
function ExcludeClipRect(dc: THDC; x1, y1, x2, y2: LongInt): LongInt; stdcall; external 'gdi32.dll' name 'ExcludeClipRect';
function InvalidateRect(hwnd: THWnd; r: Pointer; erase: TBool): TBool; stdcall; external 'user32.dll' name 'InvalidateRect';
function SetWindowTextA(hwnd: THWnd; s: PChar): TBool; stdcall; external 'user32.dll' name 'SetWindowTextA';
function GetWindowTextA(hwnd: THWnd; buf: PChar; maxLen: LongInt): LongInt; stdcall; external 'user32.dll' name 'GetWindowTextA';
function LoadCursorA(inst: THModule; name: PChar): THCursor; stdcall; external 'user32.dll' name 'LoadCursorA';
function SetFocus(hwnd: THWnd): THWnd; stdcall; external 'user32.dll' name 'SetFocus';
function SetWindowLongA(hwnd: THWnd; idx: LongInt; val: LongInt): LongInt; stdcall; external 'user32.dll' name 'SetWindowLongA';
function CallWindowProcA(prev: TWndProc; hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall; external 'user32.dll' name 'CallWindowProcA';
function ClientToScreen(hwnd: THWnd; var pt: TPoint): TBool; stdcall; external 'user32.dll' name 'ClientToScreen';
function IsIconic(hwnd: THWnd): TBool; stdcall; external 'user32.dll' name 'IsIconic';
function GetForegroundWindow: THWnd; stdcall; external 'user32.dll' name 'GetForegroundWindow';
function GetSystemMetrics(idx: LongInt): LongInt; stdcall; external 'user32.dll' name 'GetSystemMetrics';

{ gdi32.dll }
function CreateCompatibleDC(hdc: THDC): THDC; stdcall; external 'gdi32.dll' name 'CreateCompatibleDC';
function DeleteDC(hdc: THDC): TBool; stdcall; external 'gdi32.dll' name 'DeleteDC';
function SelectObject(hdc: THDC; obj: THandle): THandle; stdcall; external 'gdi32.dll' name 'SelectObject';
function DeleteObject(obj: THandle): TBool; stdcall; external 'gdi32.dll' name 'DeleteObject';
function BitBlt(dst: THDC; x, y, w, h: LongInt; src: THDC; sx, sy: LongInt; rop: LongWord): TBool; stdcall; external 'gdi32.dll' name 'BitBlt';
function CreateDIBSection(hdc: THDC; var bi: TBitmapInfo; usage: LongWord; var bits: Pointer; section: THandle; offset: LongWord): THBitmap; stdcall; external 'gdi32.dll' name 'CreateDIBSection';
function GetStockObject(idx: LongInt): THandle; stdcall; external 'gdi32.dll' name 'GetStockObject';
function ExtEscape(hdc: THDC; nEscape, cbInput: LongInt; lpszInData: Pointer; cbOutput: LongInt; lpszOutData: Pointer): LongInt; stdcall; external 'gdi32.dll' name 'ExtEscape';

{ wsock32.dll }
function WSAStartup(ver: Word; var data: TWSAData): LongInt; stdcall; external 'wsock32.dll' name 'WSAStartup';
function WSACleanup: LongInt; stdcall; external 'wsock32.dll' name 'WSACleanup';
function ws_socket(af, stype, proto: LongInt): TSocket; stdcall; external 'wsock32.dll' name 'socket';
function ws_connect(s: TSocket; var addr: TSockAddrIn; addrlen: LongInt): LongInt; stdcall; external 'wsock32.dll' name 'connect';
function ws_send(s: TSocket; buf: Pointer; len, flags: LongInt): LongInt; stdcall; external 'wsock32.dll' name 'send';
function ws_recv(s: TSocket; buf: Pointer; len, flags: LongInt): LongInt; stdcall; external 'wsock32.dll' name 'recv';
function ws_closesocket(s: TSocket): LongInt; stdcall; external 'wsock32.dll' name 'closesocket';
function ws_inet_addr(cp: PChar): LongWord; stdcall; external 'wsock32.dll' name 'inet_addr';
function ws_htons(v: Word): Word; stdcall; external 'wsock32.dll' name 'htons';
function ws_setsockopt(s: TSocket; level, optname: LongInt; optval: Pointer; optlen: LongInt): LongInt; stdcall; external 'wsock32.dll' name 'setsockopt';

var
  gInst: THModule = 0;
  gMain: THWnd = 0;
  gBack, gFwd, gReload, gUp, gDown, gUrl, gGo: THWnd;
  gOldUrlProc: TWndProc = nil;
  gGuiFont: THFont = 0;

  gCS: TCriticalSection;
  gSendCS: TCriticalSection;
  gOvCS: TCriticalSection;
  gMemDC: THDC = 0;
  gBmp: THBitmap = 0;
  gOldBmp: THandle = 0;
  gBits: PByte = nil;
  gCanW: LongInt = 0;
  gCanH: LongInt = 0;
  gStride: LongInt = 0;

  gOvSupported: Boolean = False;
  gOvActive: Boolean = False;
  { Accessed only by the UI thread. The desktop bitmap stays intact. }
  gKeyBrush: THBrush = 0;
  gKeyRect: TRect;
  gKeyActive: Boolean = False;
  gKeyRejected: Boolean = False;
  gOvVramBase: LongWord = 0;
  gOvVramAvail: LongWord = 0;
  gOvBuf: PByte = nil;
  gOvRecvBuf: PByte = nil;
  gOvDstX: Word = 0;
  gOvDstY: Word = 0;
  gOvDstW: Word = 0;
  gOvDstH: Word = 0;
  gOvSrcW: Word = 0;
  gOvSrcH: Word = 0;
  gOvFmt: Byte = 0;
  gOvLen: LongWord = 0;
  gOvHasFrame: Boolean = False;
  gOvNeedsUpload: Boolean = False;
  gOvPosted: LongInt = 0;
  gUpBuf: array[0..8 + OV_CHUNK_MAX - 1] of Byte;

  gSock: TSocket = INVALID_SOCKET;
  gThread: THandle = 0;
  gRunning: LongInt = 0;
  gConnGen: LongInt = 0;

  gHost: array[0..127] of Char;
  gPort: Word = 8765;

  gMetaUrl: array[0..META_MAX] of Char;
  gMetaTitle: array[0..META_MAX] of Char;
  gMetaStatus: array[0..META_MAX] of Char;

  gTileBuf: array[0..TILE_MAX - 1] of Byte;

procedure ZeroBytes(dst: PByte; count: LongInt);
var
  i: LongInt;
begin
  i := 0;
  while i < count do
  begin
    dst[i] := 0;
    i := i + 1;
  end;
end;

procedure CopyBytes(dst, src: PByte; count: LongInt);
var
  d4, s4: PU32;
  n4, i: LongInt;
begin
  if count <= 0 then Exit;
  n4 := count shr 2;
  if n4 > 0 then
  begin
    d4 := PU32(dst);
    s4 := PU32(src);
    i := 0;
    while i < n4 do
    begin
      d4[i] := s4[i];
      i := i + 1;
    end;
    i := n4 shl 2;
  end
  else
    i := 0;
  while i < count do
  begin
    dst[i] := src[i];
    i := i + 1;
  end;
end;

procedure CopyBytesRev(dst, src: PByte; count: LongInt);
var
  i: LongInt;
begin
  i := count - 1;
  while i >= 0 do
  begin
    dst[i] := src[i];
    i := i - 1;
  end;
end;

function StrLenA(s: PChar): LongInt;
var
  n: LongInt;
begin
  n := 0;
  if s <> nil then
    while s[n] <> #0 do
      n := n + 1;
  StrLenA := n;
end;

procedure CopyStrA(dst, src: PChar; maxLen: LongInt);
var
  i: LongInt;
begin
  i := 0;
  if src <> nil then
  begin
    while (i < maxLen - 1) and (src[i] <> #0) do
    begin
      dst[i] := src[i];
      i := i + 1;
    end;
  end;
  dst[i] := #0;
end;

procedure WriteU16LE(p: PByte; v: Word);
begin
  p[0] := Byte(v and $FF);
  p[1] := Byte((v shr 8) and $FF);
end;

procedure WriteI16LE(p: PByte; v: SmallInt);
begin
  WriteU16LE(p, Word(v));
end;

procedure WriteU32LE(p: PByte; v: LongWord);
begin
  p[0] := Byte(v and $FF);
  p[1] := Byte((v shr 8) and $FF);
  p[2] := Byte((v shr 16) and $FF);
  p[3] := Byte((v shr 24) and $FF);
end;

function ReadU16LE(p: PByte): Word;
begin
  ReadU16LE := Word(p[0]) or (Word(p[1]) shl 8);
end;

function ReadI16LE(p: PByte): SmallInt;
begin
  ReadI16LE := SmallInt(ReadU16LE(p));
end;

function ReadU32LE(p: PByte): LongWord;
begin
  ReadU32LE := LongWord(p[0]) or (LongWord(p[1]) shl 8) or
               (LongWord(p[2]) shl 16) or (LongWord(p[3]) shl 24);
end;

function SendAll(s: TSocket; buf: PByte; len: LongInt): Boolean;
var
  sent, n: LongInt;
begin
  sent := 0;
  while sent < len do
  begin
    n := ws_send(s, buf + sent, len - sent, 0);
    if n <= 0 then
    begin
      SendAll := False;
      Exit;
    end;
    sent := sent + n;
  end;
  SendAll := True;
end;

function RecvAll(myGen: LongInt; s: TSocket; buf: PByte; len: LongInt): Boolean;
var
  got, n: LongInt;
begin
  got := 0;
  while got < len do
  begin
    if myGen <> gConnGen then
    begin
      RecvAll := False;
      Exit;
    end;
    n := ws_recv(s, buf + got, len - got, 0);
    if n <= 0 then
    begin
      RecvAll := False;
      Exit;
    end;
    got := got + n;
  end;
  RecvAll := myGen = gConnGen;
end;

procedure SendPacket(op: LongWord; payload: PByte; len: LongInt);
var
  hdr: array[0..7] of Byte;
  s: TSocket;
begin
  EnterCriticalSection(gSendCS);
  s := gSock;
  if s <> INVALID_SOCKET then
  begin
    WriteU32LE(@hdr[0], op);
    WriteU32LE(@hdr[4], LongWord(len));
    if SendAll(s, @hdr[0], 8) then
    begin
      if len > 0 then
        SendAll(s, payload, len);
    end;
  end;
  LeaveCriticalSection(gSendCS);
end;

procedure SendHello(w, h: LongInt);
var
  p: array[0..7] of Byte;
  flags: Word;
begin
  flags := 0;
  if gOvSupported then
    flags := HELLO_FLAG_OVERLAY;
  WriteU16LE(@p[0], Word(w));
  WriteU16LE(@p[2], Word(h));
  WriteU16LE(@p[4], 24);
  WriteU16LE(@p[6], flags);
  SendPacket(OP_HELLO, @p[0], 8);
end;

procedure ProbeDineOverlay(hwnd: THWnd);
var
  hdc: THDC;
  q: TDineOvQuery;
  res: LongInt;
begin
  gKeyRejected := False;
  gOvSupported := False;
  gOvVramBase := 0;
  gOvVramAvail := 0;
  hdc := GetDC(hwnd);
  if hdc = 0 then Exit;
  ZeroBytes(@q, SizeOf(q));
  res := ExtEscape(hdc, DINE_ESC_QUERY_OVERLAY, 0, nil, SizeOf(q), @q);
  ReleaseDC(hwnd, hdc);
  if (res > 0) and ((q.features and DINE_FEAT_OVERLAY) <> 0) and
     (q.vramSize > q.freeOff) and (q.vramSize - q.freeOff >= OV_MIN_VRAM) then
  begin
    if gOvBuf = nil then
      gOvBuf := PByte(HeapAlloc(GetProcessHeap, HEAP_ZERO_MEMORY, OV_BUF_MAX));
    if gOvRecvBuf = nil then
      gOvRecvBuf := PByte(HeapAlloc(GetProcessHeap, HEAP_ZERO_MEMORY, OV_BUF_MAX));
    if (gOvBuf <> nil) and (gOvRecvBuf <> nil) then
    begin
      gOvVramBase := q.freeOff;
      gOvVramAvail := q.vramSize - q.freeOff;
      gOvSupported := True;
    end;
  end;
end;

procedure ClearKey;
begin
  if not gKeyActive then Exit;
  gKeyActive := False;
  InvalidateRect(gMain, @gKeyRect, 0);
end;

procedure ClearDineOverlay;
var
  hdc: THDC;
begin
  ClearKey;
  if not gOvActive then Exit;
  hdc := GetDC(gMain);
  if hdc <> 0 then
  begin
    ExtEscape(hdc, DINE_ESC_CLEAR_OVERLAY, 0, nil, 0, nil);
    ReleaseDC(gMain, hdc);
  end;
  gOvActive := False;
end;

procedure PresentOverlay(reupload: Boolean);
var
  hdc: THDC;
  pt: TPoint;
  scrW, scrH: LongInt;
  hasFrame, doUpload: Boolean;
  dx, dy, dw, dh, sw, sh: Word;
  fmt: Byte;
  yuvLen, off, chunk: LongWord;
  desc: TDineOvDesc;
  area: TRect;
  res: LongInt;
begin
  if not gOvSupported then Exit;
  if (IsIconic(gMain) <> 0) or (GetForegroundWindow <> gMain) then
  begin
    ClearDineOverlay;
    Exit;
  end;

  EnterCriticalSection(gOvCS);
  hasFrame := gOvHasFrame;
  dx := gOvDstX;
  dy := gOvDstY;
  dw := gOvDstW;
  dh := gOvDstH;
  sw := gOvSrcW;
  sh := gOvSrcH;
  fmt := gOvFmt;
  yuvLen := gOvLen;
  doUpload := reupload or gOvNeedsUpload;
  gOvPosted := 0;
  LeaveCriticalSection(gOvCS);

  if (not hasFrame) or (yuvLen = 0) or (yuvLen > gOvVramAvail) or (dw = 0) or (dh = 0) then
  begin
    ClearDineOverlay;
    Exit;
  end;

  pt.x := LongInt(dx);
  pt.y := LongInt(dy) + TOOLBAR_H;
  ClientToScreen(gMain, pt);
  scrW := GetSystemMetrics(SM_CXSCREEN);
  scrH := GetSystemMetrics(SM_CYSCREEN);
  if (pt.x < 0) or (pt.y < 0) or (pt.x + LongInt(dw) > scrW) or (pt.y + LongInt(dh) > scrH) then
  begin
    ClearDineOverlay;
    Exit;
  end;

  hdc := GetDC(gMain);
  if hdc = 0 then Exit;

  if doUpload then
  begin
    off := 0;
    while off < yuvLen do
    begin
      chunk := yuvLen - off;
      if chunk > OV_CHUNK_MAX then chunk := OV_CHUNK_MAX;
      EnterCriticalSection(gOvCS);
      if (not gOvHasFrame) or (off + chunk > gOvLen) then
      begin
        LeaveCriticalSection(gOvCS);
        ReleaseDC(gMain, hdc);
        ClearDineOverlay;
        Exit;
      end;
      WriteU32LE(@gUpBuf[0], gOvVramBase + off);
      WriteU16LE(@gUpBuf[4], Word(chunk));
      WriteU16LE(@gUpBuf[6], 0);
      CopyBytes(@gUpBuf[8], gOvBuf + off, LongInt(chunk));
      LeaveCriticalSection(gOvCS);
      res := ExtEscape(hdc, DINE_ESC_UPLOAD_VRAM, LongInt(8 + chunk), @gUpBuf[0], 0, nil);
      if res <= 0 then
      begin
        ReleaseDC(gMain, hdc);
        ClearDineOverlay;
        Exit;
      end;
      off := off + chunk;
    end;
    EnterCriticalSection(gOvCS);
    gOvNeedsUpload := False;
    LeaveCriticalSection(gOvCS);
  end;

  desc.srcOff := gOvVramBase;
  desc.srcW := sw;
  desc.srcH := sh;
  desc.dstX := Word(pt.x);
  desc.dstY := Word(pt.y);
  desc.dstW := dw;
  desc.dstH := dh;
  { Ask only for a keyed I420 surface. An older display rejects this
    format and we immediately retry with the ordinary descriptor. }
  res := 0;
  if (fmt = 1) and (gKeyBrush <> 0) and not gKeyRejected then
  begin
    desc.fmt := OV_KEYED_I420;
    res := ExtEscape(hdc, DINE_ESC_SET_OVERLAY, SizeOf(desc), @desc, 0, nil);
    if res > 0 then
    begin
      area.left := dx;
      area.top := LongInt(dy) + TOOLBAR_H;
      area.right := area.left + dw;
      area.bottom := area.top + dh;
      if (not gKeyActive) or (area.left <> gKeyRect.left) or
         (area.top <> gKeyRect.top) or (area.right <> gKeyRect.right) or
         (area.bottom <> gKeyRect.bottom) then
      begin
        ClearKey;
        gKeyRect := area;
        gKeyActive := FillRect(hdc, gKeyRect, gKeyBrush) <> 0;
        if not gKeyActive then res := 0;
      end;
    end;
    if res <= 0 then gKeyRejected := True;
  end;
  if res <= 0 then
  begin
    ClearKey;
    desc.fmt := LongWord(fmt);
    res := ExtEscape(hdc, DINE_ESC_SET_OVERLAY, SizeOf(desc), @desc, 0, nil);
  end;
  ReleaseDC(gMain, hdc);
  gOvActive := (res > 0);
end;

procedure SendResize(w, h: LongInt);
var
  p: array[0..3] of Byte;
begin
  WriteU16LE(@p[0], Word(w));
  WriteU16LE(@p[2], Word(h));
  SendPacket(OP_RESIZE, @p[0], 4);
end;

procedure SendAction(act: Byte);
begin
  SendPacket(OP_ACTION, @act, 1);
end;

procedure SendMouse(kind, btn: Byte; x, y, delta: SmallInt);
var
  p: array[0..7] of Byte;
begin
  p[0] := kind;
  p[1] := btn;
  WriteI16LE(@p[2], x);
  WriteI16LE(@p[4], y);
  WriteI16LE(@p[6], delta);
  SendPacket(OP_MOUSE, @p[0], 8);
end;

procedure SendKey(kind: Byte; vk, ch: Word);
var
  p: array[0..4] of Byte;
begin
  p[0] := kind;
  WriteU16LE(@p[1], vk);
  WriteU16LE(@p[3], ch);
  SendPacket(OP_KEY, @p[0], 5);
end;

procedure SetTitleText(s: PChar);
begin
  if gMain <> 0 then
    SetWindowTextA(gMain, s);
end;

procedure RecreateCanvas(w, h: LongInt);
var
  scr: THDC;
  bi: TBitmapInfo;
  bits: Pointer;
  newDC: THDC;
  newBmp: THBitmap;
  oldBmp: THandle;
  stride: LongInt;
begin
  if w < 160 then w := 160;
  if h < 120 then h := 120;
  stride := (w * 3 + 3) and (not 3);
  ZeroBytes(@bi, SizeOf(bi));
  bi.bmiHeader.biSize := SizeOf(TBitmapInfoHeader);
  bi.bmiHeader.biWidth := w;
  bi.bmiHeader.biHeight := -h; { top-down DIB: matches host BGR order directly }
  bi.bmiHeader.biPlanes := 1;
  bi.bmiHeader.biBitCount := 24;
  bi.bmiHeader.biCompression := BI_RGB;
  bi.bmiHeader.biSizeImage := LongWord(stride * h);

  scr := GetDC(gMain);
  newDC := CreateCompatibleDC(scr);
  bits := nil;
  newBmp := CreateDIBSection(newDC, bi, DIB_RGB_COLORS, bits, 0, 0);
  ReleaseDC(gMain, scr);
  if (newBmp = 0) or (bits = nil) then
  begin
    if newBmp <> 0 then DeleteObject(newBmp);
    DeleteDC(newDC);
    Exit;
  end;
  oldBmp := SelectObject(newDC, newBmp);
  { Clear to white background }
  ZeroBytes(PByte(bits), stride * h);
  EnterCriticalSection(gCS);
  if gMemDC <> 0 then
  begin
    SelectObject(gMemDC, gOldBmp);
    DeleteObject(gBmp);
    DeleteDC(gMemDC);
  end;
  gMemDC := newDC;
  gBmp := newBmp;
  gOldBmp := oldBmp;
  gBits := PByte(bits);
  gCanW := w;
  gCanH := h;
  gStride := stride;
  LeaveCriticalSection(gCS);
end;

procedure ApplyScroll(dy: SmallInt);
var
  shift, rows, y: LongInt;
  dst, src: PByte;
begin
  EnterCriticalSection(gCS);
  if (gBits <> nil) and (gCanH > 0) and (gStride > 0) then
  begin
    if dy < 0 then
    begin
      shift := -LongInt(dy);
      if shift < gCanH then
      begin
        rows := gCanH - shift;
        y := 0;
        while y < rows do
        begin
          dst := gBits + y * gStride;
          src := gBits + (y + shift) * gStride;
          CopyBytes(dst, src, gStride);
          y := y + 1;
        end;
      end;
    end
    else if dy > 0 then
    begin
      shift := LongInt(dy);
      if shift < gCanH then
      begin
        y := gCanH - 1;
        while y >= shift do
        begin
          dst := gBits + y * gStride;
          src := gBits + (y - shift) * gStride;
          CopyBytesRev(dst, src, gStride);
          y := y - 1;
        end;
      end;
    end;
  end;
  LeaveCriticalSection(gCS);
end;

procedure ApplyFill(x, y, w, h: LongInt; b, g, r: Byte);
var
  row, col, ex, ey: LongInt;
  p: PByte;
begin
  EnterCriticalSection(gCS);
  if gBits <> nil then
  begin
    ex := x + w; if ex > gCanW then ex := gCanW;
    ey := y + h; if ey > gCanH then ey := gCanH;
    row := y;
    if row < 0 then row := 0;
    while row < ey do
    begin
      col := x;
      if col < 0 then col := 0;
      p := gBits + row * gStride + col * 3;
      while col < ex do
      begin
        p[0] := b;
        p[1] := g;
        p[2] := r;
        p := p + 3;
        col := col + 1;
      end;
      row := row + 1;
    end;
  end;
  LeaveCriticalSection(gCS);
end;

procedure ApplyTile(x, y, w, h: LongInt; data: PByte);
var
  row, copyW, maxH, rowBytes: LongInt;
  dst, src: PByte;
begin
  EnterCriticalSection(gCS);
  if gBits <> nil then
  begin
    rowBytes := w * 3;
    copyW := w;
    if x + copyW > gCanW then copyW := gCanW - x;
    maxH := h;
    if y + maxH > gCanH then maxH := gCanH - y;
    if (x >= 0) and (y >= 0) and (copyW > 0) and (maxH > 0) then
    begin
      row := 0;
      while row < maxH do
      begin
        dst := gBits + (y + row) * gStride + x * 3;
        src := data + row * rowBytes;
        CopyBytes(dst, src, copyW * 3);
        row := row + 1;
      end;
    end;
  end;
  LeaveCriticalSection(gCS);
end;

procedure CloseConnection;
var
  s: TSocket;
begin
  EnterCriticalSection(gSendCS);
  gRunning := 0;
  gConnGen := gConnGen + 1;
  s := gSock;
  gSock := INVALID_SOCKET;
  LeaveCriticalSection(gSendCS);
  if s <> INVALID_SOCKET then
    ws_closesocket(s);
  if gThread <> 0 then
  begin
    CloseHandle(gThread);
    gThread := 0;
  end;
end;

{ Return True only for a failed TCP connect or loss of a working session.
  A server that closes before sending a frame may have declined approval. }
function ConnectOnce(myGen: LongInt; var delivered: Boolean): Boolean;
var
  s: TSocket;
  sa: TSockAddrIn;
  nodelay: LongInt;
  hdr: array[0..7] of Byte;
  op, len, yuvLen: LongWord;
  tx, ty, tw, th: LongInt;
  dx, dy_u, dw, dh, sw, sh: Word;
  dy: SmallInt;
  kind, fmt: Byte;
  shouldPost: Boolean;
  swapPtr: PByte;
  metaLen: LongInt;
  tmp: array[0..META_MAX] of Byte;
  w, h: LongInt;
begin
  ConnectOnce := False;
  delivered := False;

  s := ws_socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
  if s = INVALID_SOCKET then
  begin
    CopyStrA(@gMetaStatus[0], 'PIL Browser - socket error', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
    Exit;
  end;

  ZeroBytes(@sa, SizeOf(sa));
  sa.sin_family := AF_INET;
  sa.sin_port := ws_htons(gPort);
  sa.sin_addr := ws_inet_addr(@gHost[0]);
  if sa.sin_addr = INADDR_NONE then
  begin
    ws_closesocket(s);
    CopyStrA(@gMetaStatus[0], 'PIL Browser - invalid IP (use @ip:port in URL bar)', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
    Exit;
  end;

  if ws_connect(s, sa, SizeOf(sa)) = SOCKET_ERROR then
  begin
    ws_closesocket(s);
    ConnectOnce := True;
    Exit;
  end;

  nodelay := 1;
  ws_setsockopt(s, IPPROTO_TCP, TCP_NODELAY, @nodelay, SizeOf(nodelay));

  EnterCriticalSection(gCS);
  w := gCanW;
  h := gCanH;
  LeaveCriticalSection(gCS);
  { Publish the socket and send HELLO before the UI can send input.
    Win32 critical sections can be re-entered by their owning thread. }
  EnterCriticalSection(gSendCS);
  if (myGen <> gConnGen) or (gRunning = 0) then
  begin
    LeaveCriticalSection(gSendCS);
    ws_closesocket(s);
    Exit;
  end;
  gSock := s;
  SendHello(w, h);
  LeaveCriticalSection(gSendCS);

  while (gRunning <> 0) and (myGen = gConnGen) do
  begin
    if not RecvAll(myGen, s, @hdr[0], 8) then Break;
    op := ReadU32LE(@hdr[0]);
    len := ReadU32LE(@hdr[4]);

    if (op = OP_SCROLL) and (len = 4) then
    begin
      if not RecvAll(myGen, s, @tmp[0], 4) then Break;
      dy := ReadI16LE(@tmp[0]);
      ApplyScroll(dy);
    end
    else if (op = OP_FILL) and (len = 12) then
    begin
      if not RecvAll(myGen, s, @tmp[0], 12) then Break;
      tx := ReadU16LE(@tmp[0]);
      ty := ReadU16LE(@tmp[2]);
      tw := ReadU16LE(@tmp[4]);
      th := ReadU16LE(@tmp[6]);
      ApplyFill(tx, ty, tw, th, tmp[8], tmp[9], tmp[10]);
    end
    else if (op = OP_TILE) and (len >= 8) and (len - 8 <= TILE_MAX) then
    begin
      if not RecvAll(myGen, s, @tmp[0], 8) then Break;
      tx := ReadU16LE(@tmp[0]);
      ty := ReadU16LE(@tmp[2]);
      tw := ReadU16LE(@tmp[4]);
      th := ReadU16LE(@tmp[6]);
      if (len > 8) then
        if not RecvAll(myGen, s, @gTileBuf[0], LongInt(len - 8)) then Break;
      if LongWord(tw * th * 3) = len - 8 then
        ApplyTile(tx, ty, tw, th, @gTileBuf[0]);
    end
    else if (op = OP_COMMIT) and (len = 0) then
    begin
      delivered := True;
      PostMessageA(gMain, WM_APP_FRAME, 0, 0);
    end
    else if (op = OP_META) and (len >= 1) and (len <= META_MAX + 1) then
    begin
      if not RecvAll(myGen, s, @tmp[0], LongInt(len)) then Break;
      kind := tmp[0];
      metaLen := LongInt(len) - 1;
      if metaLen > META_MAX - 1 then metaLen := META_MAX - 1;
      if kind = 1 then
      begin
        if metaLen > 0 then CopyBytes(@gMetaUrl[0], @tmp[1], metaLen);
        gMetaUrl[metaLen] := #0;
        PostMessageA(gMain, WM_APP_META, 1, 0);
      end
      else if kind = 2 then
      begin
        if metaLen > 0 then CopyBytes(@gMetaTitle[0], @tmp[1], metaLen);
        gMetaTitle[metaLen] := #0;
        PostMessageA(gMain, WM_APP_META, 2, 0);
      end
      else if kind = 3 then
      begin
        if metaLen > 0 then CopyBytes(@gMetaStatus[0], @tmp[1], metaLen);
        gMetaStatus[metaLen] := #0;
        PostMessageA(gMain, WM_APP_META, 3, 0);
      end;
    end
    else if (op = OP_OVERLAY) and (len >= 14) and (len - 14 <= OV_BUF_MAX) then
    begin
      if not RecvAll(myGen, s, @tmp[0], 14) then Break;
      dx := ReadU16LE(@tmp[0]);
      dy_u := ReadU16LE(@tmp[2]);
      dw := ReadU16LE(@tmp[4]);
      dh := ReadU16LE(@tmp[6]);
      sw := ReadU16LE(@tmp[8]);
      sh := ReadU16LE(@tmp[10]);
      fmt := tmp[12];
      yuvLen := len - 14;
      if gOvSupported and (gOvRecvBuf <> nil) and (gOvBuf <> nil) and (yuvLen > 0) then
      begin
        if not RecvAll(myGen, s, gOvRecvBuf, LongInt(yuvLen)) then Break;
        EnterCriticalSection(gOvCS);
        swapPtr := gOvBuf;
        gOvBuf := gOvRecvBuf;
        gOvRecvBuf := swapPtr;
        gOvDstX := dx;
        gOvDstY := dy_u;
        gOvDstW := dw;
        gOvDstH := dh;
        gOvSrcW := sw;
        gOvSrcH := sh;
        gOvFmt := fmt;
        gOvLen := yuvLen;
        gOvHasFrame := True;
        gOvNeedsUpload := True;
        shouldPost := (gOvPosted = 0);
        if shouldPost then gOvPosted := 1;
        LeaveCriticalSection(gOvCS);
        if shouldPost then
          PostMessageA(gMain, WM_APP_OVERLAY, 0, 0);
      end
      else
      begin
        while yuvLen > 0 do
        begin
          if yuvLen > TILE_MAX then
          begin
            if not RecvAll(myGen, s, @gTileBuf[0], TILE_MAX) then Break;
            yuvLen := yuvLen - TILE_MAX;
          end
          else
          begin
            if not RecvAll(myGen, s, @gTileBuf[0], LongInt(yuvLen)) then Break;
            yuvLen := 0;
          end;
        end;
      end;
    end
    else if (op = OP_OVERLAY_CLEAR) and (len = 0) then
    begin
      EnterCriticalSection(gOvCS);
      gOvHasFrame := False;
      gOvLen := 0;
      gOvNeedsUpload := False;
      LeaveCriticalSection(gOvCS);
      PostMessageA(gMain, WM_APP_OVERLAY, 1, 0);
    end
    else
    begin
      { Drain unknown packet safely }
      while len > 0 do
      begin
        if len > TILE_MAX then
        begin
          if not RecvAll(myGen, s, @gTileBuf[0], TILE_MAX) then Break;
          len := len - TILE_MAX;
        end
        else
        begin
          if not RecvAll(myGen, s, @gTileBuf[0], LongInt(len)) then Break;
          len := 0;
        end;
      end;
    end;
  end;

  EnterCriticalSection(gSendCS);
  if (myGen = gConnGen) and (gSock = s) then
  begin
    gSock := INVALID_SOCKET;
    ws_closesocket(s);
    EnterCriticalSection(gOvCS);
    gOvHasFrame := False;
    gOvNeedsUpload := False;
    gOvPosted := 0;
    gOvLen := 0;
    LeaveCriticalSection(gOvCS);
    PostMessageA(gMain, WM_APP_OVERLAY, 1, 0);
    ConnectOnce := delivered;
    if not delivered then
    begin
      CopyStrA(@gMetaStatus[0], 'PIL Browser - disconnected (check host, then enter @ip:port)', META_MAX);
      PostMessageA(gMain, WM_APP_META, 3, 0);
    end;
  end;
  LeaveCriticalSection(gSendCS);
end;

function NetThread(param: Pointer): LongWord; stdcall;
var
  myGen: LongInt;
  delay, started: LongWord;
  delivered: Boolean;
begin
  NetThread := 0;
  myGen := LongInt(param);
  delay := 1000;
  started := GetTickCount;
  while (myGen = gConnGen) and (gRunning <> 0) do
  begin
    if not ConnectOnce(myGen, delivered) then Exit;
    if (myGen <> gConnGen) or (gRunning = 0) then Exit;
    if delivered then
    begin
      delay := 1000;
      started := GetTickCount;
    end;
    { Retry off the UI thread, within the host's 90-second resume window.
      Subtract ticks as unsigned values to tolerate the Win9x tick wrap. }
    if LongWord(GetTickCount - started) >= 90000 - delay then Break;
    CopyStrA(@gMetaStatus[0], 'PIL Browser - reconnecting (check host for approval)', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
    Sleep(delay);
    if LongWord(GetTickCount - started) >= 90000 then Break;
    if delay < 8000 then delay := delay * 2;
  end;
  if (myGen = gConnGen) and (gRunning <> 0) then
  begin
    CopyStrA(@gMetaStatus[0], 'PIL Browser - reconnect expired (enter @ip:port)', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
  end;
end;

procedure StartConnection;
var
  tid: LongWord;
begin
  CloseConnection;
  ClearDineOverlay;
  EnterCriticalSection(gOvCS);
  gOvHasFrame := False;
  gOvPosted := 0;
  gOvNeedsUpload := False;
  gOvLen := 0;
  LeaveCriticalSection(gOvCS);
  if gHost[0] = #0 then
  begin
    CopyStrA(@gMetaStatus[0], 'PIL Browser - enter @ip:port in URL bar', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
    Exit;
  end;
  gRunning := 1;
  CopyStrA(@gMetaStatus[0], 'PIL Browser - connecting...', META_MAX);
  PostMessageA(gMain, WM_APP_META, 3, 0);
  tid := 0;
  gThread := CreateThread(nil, 0, @NetThread, Pointer(gConnGen), 0, tid);
  if gThread = 0 then
  begin
    gRunning := 0;
    CopyStrA(@gMetaStatus[0], 'PIL Browser - could not start network thread', META_MAX);
    PostMessageA(gMain, WM_APP_META, 3, 0);
  end;
end;

function ParseHostPort(s: PChar): Boolean;
var
  i, j: LongInt;
  portVal: LongWord;
  havePort: Boolean;
begin
  ParseHostPort := False;
  if s = nil then Exit;
  i := 0;
  while (s[i] = ' ') or (s[i] = #9) or (s[i] = '@') do
    i := i + 1;
  if s[i] = #0 then Exit;
  j := 0;
  havePort := False;
  portVal := 0;
  while (s[i] <> #0) and (s[i] <> ' ') and (s[i] <> #13) and (s[i] <> #10) do
  begin
    if s[i] = ':' then
    begin
      havePort := True;
      i := i + 1;
      Break;
    end;
    if j < 126 then
    begin
      gHost[j] := s[i];
      j := j + 1;
    end;
    i := i + 1;
  end;
  gHost[j] := #0;
  if j = 0 then Exit;
  if havePort then
  begin
    while (s[i] >= '0') and (s[i] <= '9') do
    begin
      portVal := portVal * 10 + LongWord(Ord(s[i]) - Ord('0'));
      i := i + 1;
    end;
    if (portVal > 0) and (portVal <= 65535) then
      gPort := Word(portVal)
    else
      gPort := 8765;
  end
  else
    gPort := 8765;
  ParseHostPort := True;
end;

procedure LoadConfigOrArgs;
var
  cmd: PChar;
  i: LongInt;
  inQuote: Boolean;
  cfgPath: array[0..260] of Char;
  buf: array[0..127] of Char;
  len, lastSlash, got: LongWord;
  fh: THandle;
begin
  gHost[0] := #0;
  gPort := 8765;
  cmd := GetCommandLineA;
  if cmd <> nil then
  begin
    i := 0;
    inQuote := False;
    while cmd[i] <> #0 do
    begin
      if cmd[i] = '"' then inQuote := not inQuote
      else if (not inQuote) and ((cmd[i] = ' ') or (cmd[i] = #9)) then Break;
      i := i + 1;
    end;
    while (cmd[i] = ' ') or (cmd[i] = #9) do i := i + 1;
    if cmd[i] <> #0 then
      if ParseHostPort(cmd + i) then Exit;
  end;

  { Fall back to PILBROW.CFG next to PILBROW.EXE }
  len := GetModuleFileNameA(0, @cfgPath[0], 250);
  if len > 0 then
  begin
    lastSlash := 0;
    for i := 0 to LongInt(len) - 1 do
      if (cfgPath[i] = '\') or (cfgPath[i] = '/') then lastSlash := LongWord(i + 1);
    CopyStrA(@cfgPath[lastSlash], 'PILBROW.CFG', 16);
    fh := CreateFileA(@cfgPath[0], GENERIC_READ, FILE_SHARE_READ, nil, OPEN_EXISTING, 0, 0);
    if fh <> INVALID_HANDLE_VAL then
    begin
      got := 0;
      if ReadFile(fh, @buf[0], 120, got, nil) <> 0 then
      begin
        buf[got] := #0;
        ParseHostPort(@buf[0]);
      end;
      CloseHandle(fh);
    end;
  end;
end;

procedure NavigateFromUrlBox;
var
  buf: array[0..META_MAX] of Char;
  n: LongInt;
begin
  n := GetWindowTextA(gUrl, @buf[0], META_MAX);
  buf[n] := #0;
  if n <= 0 then Exit;
  if buf[0] = '@' then
  begin
    if ParseHostPort(@buf[0]) then
      StartConnection;
    Exit;
  end;
  SendPacket(OP_NAV, @buf[0], n);
  SetFocus(gMain);
end;

function UrlProc(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall;
begin
  if (msg = WM_KEYDOWN) and (wp = $0D) then
  begin
    NavigateFromUrlBox;
    UrlProc := 0;
    Exit;
  end;
  if (msg = WM_CHAR) and (wp = $0D) then
  begin
    UrlProc := 0;
    Exit;
  end;
  UrlProc := CallWindowProcA(gOldUrlProc, hwnd, msg, wp, lp);
end;

procedure LayoutControls(cw, ch: LongInt);
var
  urlW: LongInt;
begin
  MoveWindow(gBack,   2,  3, 24, 22, 1);
  MoveWindow(gFwd,   28,  3, 24, 22, 1);
  MoveWindow(gReload,54,  3, 24, 22, 1);
  MoveWindow(gUp,    80,  3, 22, 22, 1);
  MoveWindow(gDown, 104,  3, 22, 22, 1);
  urlW := cw - 128 - 40;
  if urlW < 80 then urlW := 80;
  MoveWindow(gUrl,  128,  3, urlW, 22, 1);
  MoveWindow(gGo,   130 + urlW, 3, 36, 22, 1);
end;

function MainProc(hwnd: THWnd; msg: LongWord; wp: TWParam; lp: TLParam): TLResult; stdcall;
var
  ps: TPaintStruct;
  hdc: THDC;
  r: TRect;
  cw, ch, mx, my: LongInt;
  delta: SmallInt;
begin
  MainProc := 0;
  case msg of
    WM_CREATE:
    begin
      gGuiFont := GetStockObject(DEFAULT_GUI_FONT);
      gBack   := CreateWindowExA(0, 'BUTTON', '<', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 24, 22, hwnd, IDC_BACK, gInst, nil);
      gFwd    := CreateWindowExA(0, 'BUTTON', '>', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 24, 22, hwnd, IDC_FWD, gInst, nil);
      gReload := CreateWindowExA(0, 'BUTTON', 'R', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 24, 22, hwnd, IDC_RELOAD, gInst, nil);
      gUp     := CreateWindowExA(0, 'BUTTON', '^', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 22, 22, hwnd, IDC_UP, gInst, nil);
      gDown   := CreateWindowExA(0, 'BUTTON', 'v', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 22, 22, hwnd, IDC_DOWN, gInst, nil);
      gUrl    := CreateWindowExA(WS_EX_CLIENTEDGE, 'EDIT', '', WS_CHILD or WS_VISIBLE or WS_TABSTOP or ES_AUTOHSCROLL, 0, 0, 200, 22, hwnd, IDC_URL, gInst, nil);
      gGo     := CreateWindowExA(0, 'BUTTON', 'Go', WS_CHILD or WS_VISIBLE or BS_PUSHBUTTON, 0, 0, 36, 22, hwnd, IDC_GO, gInst, nil);
      if gGuiFont <> 0 then
      begin
        SendMessageA(gBack,   WM_SETFONT, gGuiFont, 0);
        SendMessageA(gFwd,    WM_SETFONT, gGuiFont, 0);
        SendMessageA(gReload, WM_SETFONT, gGuiFont, 0);
        SendMessageA(gUp,     WM_SETFONT, gGuiFont, 0);
        SendMessageA(gDown,   WM_SETFONT, gGuiFont, 0);
        SendMessageA(gUrl,    WM_SETFONT, gGuiFont, 0);
        SendMessageA(gGo,     WM_SETFONT, gGuiFont, 0);
      end;
      gOldUrlProc := TWndProc(SetWindowLongA(gUrl, GWL_WNDPROC, LongInt(@UrlProc)));
      GetClientRect(hwnd, r);
      cw := r.right - r.left;
      ch := r.bottom - r.top;
      LayoutControls(cw, ch);
      RecreateCanvas(cw, ch - TOOLBAR_H);
      gMain := hwnd;
      gKeyBrush := CreateSolidBrush(OV_COLORKEY);
      ProbeDineOverlay(hwnd);
      StartConnection;
    end;

    WM_MOVE:
      if gOvActive then
        PresentOverlay(False);

    WM_ACTIVATE:
      if (wp and $FFFF) = 0 then
        ClearDineOverlay
      else if gOvHasFrame then
        PresentOverlay(False);

    WM_DISPLAYCHANGE:
    begin
      ClearDineOverlay;
      ProbeDineOverlay(hwnd);
    end;

    WM_SIZE:
    begin
      cw := LongInt(lp and $FFFF);
      ch := LongInt((lp shr 16) and $FFFF);
      LayoutControls(cw, ch);
      if (cw > 0) and (ch > TOOLBAR_H) then
      begin
        ClearDineOverlay;
        RecreateCanvas(cw, ch - TOOLBAR_H);
        SendResize(gCanW, gCanH);
      end;
    end;

    WM_COMMAND:
    begin
      case wp and $FFFF of
        IDC_BACK:   begin SendAction(1); SetFocus(hwnd); end;
        IDC_FWD:    begin SendAction(2); SetFocus(hwnd); end;
        IDC_RELOAD: begin SendAction(3); SetFocus(hwnd); end;
        IDC_UP:     begin SendAction(5); SetFocus(hwnd); end;
        IDC_DOWN:   begin SendAction(6); SetFocus(hwnd); end;
        IDC_GO:     NavigateFromUrlBox;
      end;
    end;

    WM_MOUSEMOVE:
    begin
      mx := SmallInt(lp and $FFFF);
      my := SmallInt((lp shr 16) and $FFFF) - TOOLBAR_H;
      if my >= 0 then
        SendMouse(0, 0, SmallInt(mx), SmallInt(my), 0);
    end;

    WM_LBUTTONDOWN:
    begin
      mx := SmallInt(lp and $FFFF);
      my := SmallInt((lp shr 16) and $FFFF) - TOOLBAR_H;
      if my >= 0 then
      begin
        SetFocus(hwnd);
        SendMouse(1, 1, SmallInt(mx), SmallInt(my), 0);
      end;
    end;

    WM_LBUTTONUP:
    begin
      mx := SmallInt(lp and $FFFF);
      my := SmallInt((lp shr 16) and $FFFF) - TOOLBAR_H;
      if my >= 0 then
        SendMouse(2, 1, SmallInt(mx), SmallInt(my), 0);
    end;

    WM_RBUTTONDOWN:
    begin
      mx := SmallInt(lp and $FFFF);
      my := SmallInt((lp shr 16) and $FFFF) - TOOLBAR_H;
      if my >= 0 then
      begin
        SetFocus(hwnd);
        SendMouse(1, 2, SmallInt(mx), SmallInt(my), 0);
      end;
    end;

    WM_RBUTTONUP:
    begin
      mx := SmallInt(lp and $FFFF);
      my := SmallInt((lp shr 16) and $FFFF) - TOOLBAR_H;
      if my >= 0 then
        SendMouse(2, 2, SmallInt(mx), SmallInt(my), 0);
    end;

    WM_MOUSEWHEEL:
    begin
      delta := SmallInt((wp shr 16) and $FFFF);
      SendMouse(3, 0, SmallInt(gCanW shr 1), SmallInt(gCanH shr 1), delta);
    end;

    WM_KEYDOWN, WM_SYSKEYDOWN:
      SendKey(1, Word(wp and $FFFF), 0);

    WM_KEYUP:
      SendKey(2, Word(wp and $FFFF), 0);

    WM_CHAR:
      SendKey(3, 0, Word(wp and $FFFF));

    WM_SETFOCUS:
      ;

    WM_APP_FRAME:
      InvalidateRect(hwnd, nil, 0);

    WM_APP_OVERLAY:
      if wp = 0 then
        PresentOverlay(False)
      else
        ClearDineOverlay;

    WM_APP_META:
    begin
      if wp = 1 then
        SetWindowTextA(gUrl, @gMetaUrl[0])
      else if wp = 2 then
        SetTitleText(@gMetaTitle[0])
      else if wp = 3 then
        SetTitleText(@gMetaStatus[0]);
    end;

    WM_PAINT:
    begin
      hdc := BeginPaint(hwnd, ps);
      if gKeyActive then
      begin
        FillRect(hdc, gKeyRect, gKeyBrush);
        ExcludeClipRect(hdc, gKeyRect.left, gKeyRect.top, gKeyRect.right, gKeyRect.bottom);
      end;
      EnterCriticalSection(gCS);
      if gMemDC <> 0 then
        BitBlt(hdc, 0, TOOLBAR_H, gCanW, gCanH, gMemDC, 0, 0, SRCCOPY);
      LeaveCriticalSection(gCS);
      EndPaint(hwnd, ps);
    end;

    WM_DESTROY:
    begin
      ClearDineOverlay;
      CloseConnection;
      if gKeyBrush <> 0 then DeleteObject(gKeyBrush);
      EnterCriticalSection(gCS);
      if gMemDC <> 0 then
      begin
        SelectObject(gMemDC, gOldBmp);
        DeleteObject(gBmp);
        DeleteDC(gMemDC);
        gMemDC := 0;
      end;
      LeaveCriticalSection(gCS);
      PostQuitMessage(0);
    end;

  else
    MainProc := DefWindowProcA(hwnd, msg, wp, lp);
  end;
end;

procedure WinMainCRTStartup; stdcall; [public, alias: '_WinMainCRTStartup'];
var
  wsa: TWSAData;
  wc: TWndClassA;
  msg: TMsg;
begin
  InitializeCriticalSection(gCS);
  InitializeCriticalSection(gSendCS);
  InitializeCriticalSection(gOvCS);
  WSAStartup($0101, wsa);
  gInst := GetModuleHandleA(nil);
  LoadConfigOrArgs;

  ZeroBytes(@wc, SizeOf(wc));
  wc.style := CS_HREDRAW or CS_VREDRAW;
  wc.lpfnWndProc := @MainProc;
  wc.hInstance := gInst;
  wc.hCursor := LoadCursorA(0, PChar(IDC_ARROW));
  wc.hbrBackground := THBrush(COLOR_BTNFACE + 1);
  wc.lpszClassName := 'PILBrowClass';
  RegisterClassA(wc);

  gMain := CreateWindowExA(
    0,
    'PILBrowClass',
    'PIL Local Browser',
    WS_OVERLAPPEDWINDOW,
    CW_USEDEFAULT, CW_USEDEFAULT, 800, 560,
    0, 0, gInst, nil
  );
  if gMain <> 0 then
  begin
    ShowWindow(gMain, SW_SHOWNORMAL);
    UpdateWindow(gMain);
    while GetMessageA(msg, 0, 0, 0) <> 0 do
    begin
      TranslateMessage(msg);
      DispatchMessageA(msg);
    end;
  end;

  CloseConnection;
  { A cancelled worker can still be returning from Winsock or sleeping.
    ExitProcess releases all process resources after stopping those threads. }
  ExitProcess(0);
end;

end.
