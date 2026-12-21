
[Code]
const
  SeedHash = '@SEED_HASH@';
var
  Previous: TStringList;

function Attributes(Path: String): LongWord;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function OrdinaryPath(Path: String): Boolean;
var
  Attr: LongWord;
begin
  Result := False;
  while Path <> '' do begin
    Attr := Attributes(Path);
    if (Attr and $400) <> 0 then Exit; { Missing or reparse point }
    if CompareText(Path, ExpandConstant('{app}')) = 0 then begin
      Result := True;
      Exit;
    end;
    if ExtractFileDir(Path) = Path then Exit;
    Path := ExtractFileDir(Path);
  end;
end;

procedure ReadInventory(Path, Hash: String; Entries: TStringList);
var
  Data: AnsiString;
  Lines: TStringList;
begin
  if not LoadStringFromFile(Path, Data) then Exit;
  if CompareText(GetSHA256OfString(Data), Hash) <> 0 then Exit;
  Lines := TStringList.Create;
  try
    Lines.Text := UTF8Decode(Data);
    Entries.AddStrings(Lines);
  finally
    Lines.Free;
  end;
end;

procedure RemoveObsolete(Current: TStringList);
var
  Names: TStringList;
  I: Integer;
  Name, Path, Hash, Root: String;
begin
  Names := TStringList.Create;
  try
    Names.Sorted := True;
    for I := 0 to Current.Count - 1 do
      Names.Add(Copy(Current[I], 67, MaxInt));
    Root := ExpandConstant('{app}');
    for I := 0 to Previous.Count - 1 do begin
      Name := Copy(Previous[I], 67, MaxInt);
      if (Name = '') or (Names.IndexOf(Name) >= 0) then Continue;
      if (Pos(':', Name) > 0) or (Pos('\..\', '\' + Name + '\') > 0) then Continue;
      Path := AddBackslash(Root) + Name;
      Hash := Copy(Previous[I], 1, 64);
      if not OrdinaryPath(Path) then Continue;
      try
        if CompareText(GetSHA256OfFile(Path), Hash) <> 0 then Continue;
        if not DeleteFile(Path) then begin
          Log('Could not remove obsolete file: ' + Path);
          Continue;
        end;
        Path := ExtractFileDir(Path);
        while CompareText(Path, Root) <> 0 do begin
          if not RemoveDir(Path) then Break;
          Path := ExtractFileDir(Path);
        end;
      except
        Log('Keeping inaccessible file: ' + Path);
      end;
    end;
  finally
    Names.Free;
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Path, Hash: String;
  Current: TStringList;
begin
  if (Step <> ssInstall) and (Step <> ssPostInstall) then Exit;
  Path := ExpandConstant('{app}\@NAME@');
  if Step = ssInstall then begin
    Previous := TStringList.Create;
    Hash := GetPreviousData('FastforgeInventory', '');
    if (Hash <> '') and OrdinaryPath(Path) then
      ReadInventory(Path, Hash, Previous);
    if (Hash = '') and (SeedHash <> '') then begin
      ExtractTemporaryFile('ff-previous.txt');
      ReadInventory(ExpandConstant('{tmp}\ff-previous.txt'), SeedHash, Previous);
    end;
  end else begin
    Current := TStringList.Create;
    try
      ReadInventory(Path, '@HASH@', Current);
      if Current.Count > 0 then RemoveObsolete(Current);
    finally
      Current.Free;
      Previous.Free;
    end;
  end;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'FastforgeInventory', '@HASH@');
end;
