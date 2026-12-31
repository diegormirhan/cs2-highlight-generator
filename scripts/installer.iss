; Inno Setup 6 script. Per-user install (no admin): the bundled HLAE folder must stay writable (ffmpeg.ini).
; build.ps1 passes the version, from src-tauri\Cargo.toml.
#ifndef Version
  #define Version "0.0.0"
#endif
; The settings of DemoTools2 without the skins of who built the app.
#define Cfg "tools\demotools2\DemoTools2.default.cfg"
[Setup]
; Paths below start at the project folder.
SourceDir=..
; Same id and folder as version 1 (Python), so installing this one replaces it.
AppId=CS2 Highlight Generator
AppName=CS2 Highlights
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\CS2HighlightGenerator
DefaultGroupName=CS2 Highlights
PrivilegesRequired=lowest
OutputDir=dist
OutputBaseFilename=CS2Highlights-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\CS2 Highlights.exe

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[InstallDelete]
Type: files; Name: "{app}\LICENCAS.txt"
Type: filesandordirs; Name: "{app}\_internal"
Type: files; Name: "{app}\CS2HighlightGenerator.exe"
Type: files; Name: "{userdesktop}\CS2 Highlight Generator.lnk"
Type: filesandordirs; Name: "{userprograms}\CS2 Highlight Generator"

[Files]
; For the window of an update, below. First, as it is read before the others.
Source: "src-tauri\icons\icon.ico"; Flags: dontcopy
Source: "dist\CS2 Highlights\*"; DestDir: "{app}"; Excludes: "DemoTools2*.cfg,*.log,ffmpeg.ini"; Flags: recursesubdirs ignoreversion
Source: "{#Cfg}"; DestDir: "{app}\tools\demotools2"; DestName: "DemoTools2.cfg"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{group}\CS2 Highlights"; Filename: "{app}\CS2 Highlights.exe"
Name: "{userdesktop}\CS2 Highlights"; Filename: "{app}\CS2 Highlights.exe"; Tasks: desktopicon

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"

[Run]
Filename: "{app}\CS2 Highlights.exe"; Description: "{cm:LaunchProgram,CS2 Highlights}"; Flags: nowait postinstall skipifsilent
; An update (update.rs) opens the app again by itself.
Filename: "{app}\CS2 Highlights.exe"; Flags: nowait skipifnotsilent

[Code]
{ An update (update.rs runs this with /SILENT) shows a small window with the name, the version and the progress, in the
  colors the person chose for the app. It covers the wizard, which goes on by itself under it. }
var
  { Drawing the bar at each step made the update 10 s longer: it is copied from two pictures made once, a full one and its end.
    Page is the bar of now, sent whole to the window: painted by the panel, it would blink. }
  Bar: TPanel;
  Page: TBitmapImage;
  Full, Tip: TBitmap;
  Percent: TNewStaticText;
  Whole, Thick, Halo: Integer; { of the bar, in pixels; Halo is the light around what is filled }
  Back, Accent, Text, Faint: TColor;

function DwmSetWindowAttribute(Wnd: HWND; Attribute: Cardinal; var Value: Integer; Size: Cardinal): Integer;
  external 'DwmSetWindowAttribute@dwmapi.dll stdcall delayload';
function GetDC(Wnd: HWND): THandle;
  external 'GetDC@user32.dll stdcall';
function ReleaseDC(Wnd: HWND; DC: THandle): Integer;
  external 'ReleaseDC@user32.dll stdcall';
function BitBlt(Dest: THandle; X, Y, Width, Height: Integer; Src: THandle; SrcX, SrcY: Integer; Rop: Cardinal): Boolean;
  external 'BitBlt@gdi32.dll stdcall';
function GetSystemMetrics(Index: Integer): Integer;
  external 'GetSystemMetrics@user32.dll stdcall';

{ A text of the settings of the app, or '' }
function Setting(const Name: String): String;
var
  Folder: String;
  Read: AnsiString;
  At: Integer;
begin
  Folder := GetEnv('CS2HL_DATA');
  if Folder = '' then
    Folder := ExpandConstant('{userappdata}');
  if LoadStringFromFile(Folder + '\CS2HighlightGenerator\settings.json', Read) then
  begin
    Result := String(Read);
    At := Pos('"' + Name + '": "', Result);
    if At = 0 then
      Result := ''
    else
    begin
      Delete(Result, 1, At + Length(Name) + 4);
      Result := Copy(Result, 1, Pos('"', Result) - 1);
    end;
  end;
end;

function Rgb(const Hex: String): TColor;
begin
  Result := StrToInt('$' + Copy(Hex, 5, 2) + Copy(Hex, 3, 2) + Copy(Hex, 1, 2));
end;

{ How much of Tint goes over Base, in percent }
function Mix(const Base, Tint: TColor; const Much: Integer): TColor;
var
  I, Unit_: Integer;
begin
  Result := 0;
  Unit_ := 1;
  for I := 1 to 3 do
  begin
    Result := Result + ((((Base div Unit_) mod 256) * (100 - Much) + ((Tint div Unit_) mod 256) * Much) div 100) * Unit_;
    Unit_ := Unit_ * 256;
  end;
end;

function Min2(const A, B: Extended): Extended;
begin
  Result := A;
  if B < A then
    Result := B;
end;

function Max2(const A, B: Extended): Extended;
begin
  Result := A;
  if B > A then
    Result := B;
end;

function Min(const A, B: Integer): Integer;
begin
  Result := Round(Min2(A, B));
end;

function Max(const A, B: Integer): Integer;
begin
  Result := Round(Max2(A, B));
end;

function Light(): Boolean;
var
  Value: Cardinal;
begin
  Result := Setting('theme') = 'light';
  if not Result and (Setting('theme') <> 'dark') then
    Result := not RegQueryDWordValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Themes\Personalize', 'AppsUseLightTheme', Value) or (Value <> 0);
end;

{ The colors of styles.css, checked by a test in update.rs }
procedure Colors();
var
  OnLight, OnDark: String;
  Tint: Integer;
begin
  OnLight := 'ff9500'; OnDark := 'ff9f0a'; Tint := 0; { orange, the first color of the app, leaves the background as it is }
  case Setting('accent') of
    'yellow': begin OnLight := 'f5c400'; OnDark := 'ffd60a'; end;
    'green': begin OnLight := '2cc26e'; OnDark := '34d27b'; end;
    'cyan': begin OnLight := '1fbccd'; OnDark := '35cfe0'; end;
    'blue': begin OnLight := '3d9bff'; OnDark := '4aa8ff'; end;
    'purple': begin OnLight := 'a57bff'; OnDark := 'b18cff'; end;
    'pink': begin OnLight := 'ff6aa8'; OnDark := 'ff7eb6'; end;
    'gray': begin OnLight := 'b4b4bd'; OnDark := 'c7c7cf'; end;
  end;
  if OnDark <> 'ff9f0a' then
    Tint := 6;
  if Light() then
  begin
    Back := Mix(Rgb('f2f2f5'), Rgb(OnDark), Tint); Accent := Rgb(OnLight); Text := Rgb('1d1d1f'); Faint := Rgb('5f5f66');
  end
  else
  begin
    Back := Mix(Rgb('1c1c1f'), Rgb(OnDark), Tint); Accent := Rgb(OnDark); Text := Rgb('f5f5f7'); Faint := Rgb('a6a6ad');
  end;
end;

function Box(const Parent: TWinControl; const Left, Top, Width, Height: Integer; const Color: TColor): TPanel;
begin
  Result := TPanel.Create(WizardForm);
  Result.Parent := Parent;
  Result.BevelOuter := bvNone;
  Result.ParentBackground := False;
  Result.Color := Color;
  Result.SetBounds(Left, Top, Width, Height);
end;

function Words(const Parent: TPanel; const Left, Top, Size: Integer; const Face, Caption: String; const Color: TColor): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.Parent := Parent;
  Result.Color := Parent.Color;
  Result.Font.Name := Face;
  Result.Font.Size := Size;
  Result.Font.Color := Color;
  Result.Caption := Caption;
  Result.Left := Left;
  Result.Top := Top;
end;

{ How far a pixel is from the edge of a bar with round ends: negative inside it }
function Edge(const X, Y, Width: Integer): Extended;
var
  A, B: Extended;
begin
  A := 0;
  if 2 * X + 1 < Thick then
    A := (Thick - 2 * X - 1) / 2.0
  else if 2 * (Width - X) - 1 < Thick then
    A := (Thick - 2 * (Width - X) + 1) / 2.0;
  B := (2 * Y + 1 - Thick) / 2.0;
  Result := Sqrt(A * A + B * B) - Thick / 2.0;
end;

{ The pixel of a bar filled up to Width. The edges are mixed with what is behind them, or they would look like steps. }
function Shade(const X, Y, Width: Integer): TColor;
var
  Far: Extended;
  Lit: TColor;
begin
  Result := Back;
  Far := 99;
  if Width > 0 then
    Far := Edge(X, Y, Width);
  if (Far > 0) and (Far < Halo) then
    Result := Mix(Result, Accent, Round(24 * (1 - Far / Halo) * (1 - Far / Halo)));
  if Far > -0.5 then
    Result := Mix(Result, Mix(Back, Faint, 25), Round(100 * Max2(0, Min2(1, 0.5 - Edge(X, Y, Whole)))));
  if Far < 0.5 then
  begin
    Lit := Mix(Accent, $FFFFFF, Round(34 * Max2(0, 1 - 1.6 * Y / Thick))); { light from above }
    Result := Mix(Result, Lit, Round(100 * Min2(1, 0.5 - Far)));
  end;
end;

{ A picture of the columns From to Till of a bar filled up to Width. Between its ends each row has a single color. }
function Slice(const From, Till, Width: Integer): TBitmap;
var
  X, Y, Next: Integer;
begin
  Result := TBitmap.Create;
  Result.Width := Till - From;
  Result.Height := Thick + 2 * Halo;
  for Y := -Halo to Thick + Halo - 1 do
  begin
    X := From;
    while X < Till do
    begin
      Next := X + 1;
      if (X >= Thick) and (X < Width - Thick) then
        Next := Min(Till, Width - Thick)
      else if (X >= Width + Halo) and (X >= Thick) and (X < Whole - Thick) then
        Next := Min(Till, Whole - Thick);
      Result.Canvas.Pen.Color := Shade(X, Y, Width);
      Result.Canvas.MoveTo(X - From, Y + Halo);
      Result.Canvas.LineTo(Next - From, Y + Halo);
      X := Next;
    end;
  end;
end;

procedure InitializeWizard();
var
  Cover: TPanel;
  Icon: TBitmapImage;
  Version, Doing: String;
  Corners: Integer;
begin
  if not WizardSilent then
    Exit;
  Colors();
  Version := 'Version'; Doing := 'Updating…';
  if (Setting('language') = 'pt') or ((Setting('language') <> 'en') and (ActiveLanguage = 'pt')) then
  begin
    Version := 'Versão'; Doing := 'Atualizando…';
  end;

  WizardForm.Caption := 'CS2 Highlights';
  WizardForm.BorderStyle := bsNone;
  WizardForm.ClientWidth := ScaleX(400);
  WizardForm.ClientHeight := ScaleY(160);
  WizardForm.Left := (GetSystemMetrics(0) - WizardForm.Width) div 2;
  WizardForm.Top := (GetSystemMetrics(1) - WizardForm.Height) div 2;

  Cover := Box(WizardForm, 0, 0, WizardForm.ClientWidth, WizardForm.ClientHeight, Back);
  Icon := TBitmapImage.Create(WizardForm);
  Icon.Parent := Cover;
  Icon.SetBounds(ScaleX(24), ScaleY(24), ScaleX(48), ScaleY(48));
  Icon.Stretch := True;
  ExtractTemporaryFile('icon.ico');
  InitializeBitmapImageFromIcon(Icon, ExpandConstant('{tmp}\icon.ico'), Back, [48, 64, 128, 256]);
  Words(Cover, ScaleX(88), ScaleY(22), 15, 'Segoe UI Semibold', 'CS2 Highlights', Text);
  Words(Cover, ScaleX(88), ScaleY(52), 9, 'Segoe UI', Version + ' {#Version}', Faint);
  Words(Cover, ScaleX(24), ScaleY(94), 9, 'Segoe UI', Doing, Faint);
  Whole := Cover.Width - ScaleX(48);
  Percent := Words(Cover, 0, ScaleY(94), 9, 'Segoe UI Semibold', '100%', Text);
  Percent.AutoSize := False;
  Percent.Alignment := taRightJustify;
  Percent.Left := ScaleX(24) + Whole - Percent.Width;
  Percent.Caption := '0%';
  Thick := ScaleY(10);
  Halo := ScaleY(7);
  Full := Slice(-Halo, Whole + Halo, Whole);
  Tip := Slice(Whole div 2 - Thick, Whole div 2 + Halo, Whole div 2);
  Bar := Box(Cover, ScaleX(24) - Halo, ScaleY(121) - Halo, Full.Width, Full.Height, Back);
  Page := TBitmapImage.Create(WizardForm);
  Page.Parent := Bar;
  Page.SetBounds(0, 0, Bar.Width, Bar.Height);
  Page.Bitmap := Slice(-Halo, Whole + Halo, 0);
  Cover.BringToFront;

  if GetWindowsVersion >= $0A0055F0 then { round corners, from Windows 11 on }
  begin
    Corners := 2;
    DwmSetWindowAttribute(WizardForm.Handle, 33, Corners, 4);
  end;
end;

procedure CurInstallProgressChanged(CurProgress, MaxProgress: Integer);
var
  Width: Integer;
  Window: THandle;
begin
  if (Bar <> nil) and (MaxProgress > 0) then
  begin
    { Its ends are round: it starts with room for both, and the last pixels come with the last file }
    Width := Min(Whole - Thick - Halo, Max(2 * Thick, Round(1.0 * Whole * CurProgress / MaxProgress)));
    if CurProgress < MaxProgress then
    begin
      BitBlt(Page.Bitmap.Canvas.Handle, 0, 0, Halo + Width - Thick, Page.Height, Full.Canvas.Handle, 0, 0, $CC0020);
      BitBlt(Page.Bitmap.Canvas.Handle, Halo + Width - Thick, 0, Tip.Width, Page.Height, Tip.Canvas.Handle, 0, 0, $CC0020);
    end
    else
      BitBlt(Page.Bitmap.Canvas.Handle, 0, 0, Page.Width, Page.Height, Full.Canvas.Handle, 0, 0, $CC0020);
    Window := GetDC(Bar.Handle);
    BitBlt(Window, 0, 0, Page.Width, Page.Height, Page.Bitmap.Canvas.Handle, 0, 0, $CC0020);
    ReleaseDC(Bar.Handle, Window);
    Percent.Caption := IntToStr(Round(100.0 * CurProgress / MaxProgress)) + '%';
    WizardForm.Update;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and (Bar <> nil) then { the last file leaves it at 99% }
  begin
    CurInstallProgressChanged(1, 1);
    Sleep(300); { to be seen }
  end;
end;

{ Half of an update is worse than none: Esc and Alt+F4 do nothing in the small window }
procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if Bar <> nil then
    Cancel := False;
end;
