#requires -Version 5.1
[CmdletBinding(DefaultParameterSetName='Create')]
param(
    [Parameter(Mandatory=$true,ParameterSetName='Create')][string]$SourceKey,
    [Parameter(Mandatory=$true,ParameterSetName='Remove')][string]$RemoveCopy
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
if($env:OS -ne 'Windows_NT' -or $PSVersionTable.PSEdition -ne 'Desktop'){
    throw 'Run this helper with Windows PowerShell 5.1 (powershell.exe).'
}
# A caller launched by PowerShell 7 can pass its incompatible PSModulePath.
# Load the Windows PowerShell modules from its own trusted installation.
Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Utility') -ErrorAction Stop
Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security') -ErrorAction Stop
$userSid=[Security.Principal.WindowsIdentity]::GetCurrent().User
$privateRoot=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'SecretTunnel-QA-PrivateKeys'

function New-PrivateDirectorySecurity {
    $security=New-Object Security.AccessControl.DirectorySecurity
    $security.SetOwner($userSid)
    $security.SetAccessRuleProtection($true,$false)
    $flags=[Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [Security.AccessControl.InheritanceFlags]::ObjectInherit
    $rule=New-Object Security.AccessControl.FileSystemAccessRule($userSid,[Security.AccessControl.FileSystemRights]::FullControl,$flags,[Security.AccessControl.PropagationFlags]::None,[Security.AccessControl.AccessControlType]::Allow)
    [void]$security.AddAccessRule($rule)
    return $security
}
function Assert-PrivateDirectory([string]$path){
    $item=Get-Item -LiteralPath $path -Force
    if(-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){
        throw 'The private-key directory must be a real directory, not a reparse point.'
    }
    $security=[IO.Directory]::GetAccessControl($path)
    if(-not $security.AreAccessRulesProtected -or $security.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $userSid.Value){
        throw 'The existing private-key directory has an unexpected owner or inherited ACL.'
    }
    $rules=$security.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])
    if($rules.Count -ne 1 -or $rules[0].IdentityReference.Value -ne $userSid.Value -or
       $rules[0].AccessControlType -ne [Security.AccessControl.AccessControlType]::Allow -or
       $rules[0].FileSystemRights -ne [Security.AccessControl.FileSystemRights]::FullControl){
        throw 'The private-key directory is not restricted to the current user.'
    }
}
function Remove-PrivateCopy([string]$path){
    $full=[IO.Path]::GetFullPath($path).TrimEnd('\')
    if(-not [string]::Equals([IO.Path]::GetDirectoryName($full),$privateRoot,[StringComparison]::OrdinalIgnoreCase) -or
       [IO.Path]::GetFileName($full) -notmatch '^st-key-[a-f0-9]{32}$'){
        throw 'Cleanup accepts only a specific directory created by this helper.'
    }
    Assert-PrivateDirectory $privateRoot
    Assert-PrivateDirectory $full
    $items=@(Get-ChildItem -LiteralPath $full -Force)
    foreach($item in $items){
        if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
           $item.Name -notin @('identity','copy-info.json')){
            throw 'Unexpected content in private-key directory; automatic cleanup refused.'
        }
    }
    $marker=Join-Path $full 'copy-info.json'
    if(-not [IO.File]::Exists($marker)){throw 'Private-copy marker is missing.'}
    $info=[IO.File]::ReadAllText($marker) | ConvertFrom-Json
    if($info.schema -ne 1 -or $info.owner_sid -ne $userSid.Value){throw 'Private-copy marker does not match the current user.'}
    foreach($item in $items){[IO.File]::Delete($item.FullName)}
    [IO.Directory]::Delete($full,$false)
}

if($PSCmdlet.ParameterSetName -eq 'Remove'){
    Remove-PrivateCopy $RemoveCopy
    @{removed=$true} | ConvertTo-Json -Compress
    return
}

$source=(Get-Item -LiteralPath $SourceKey -Force)
if($source.PSIsContainer -or $source.Length -eq 0 -or $source.Length -gt 1MB){throw 'Choose a nonempty SSH private-key file smaller than 1 MiB.'}
$beforeHash=(Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash
$beforeAcl=(Get-Acl -LiteralPath $source.FullName).Sddl
$beforeWrite=$source.LastWriteTimeUtc.Ticks
$copyDirectory=$null
$inputStream=$null
$outputStream=$null
try {
    # Apply the DACL at creation, before any private bytes exist in the directory.
    [void][IO.Directory]::CreateDirectory($privateRoot,(New-PrivateDirectorySecurity))
    Assert-PrivateDirectory $privateRoot
    $copyDirectory=Join-Path $privateRoot ('st-key-'+[Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($copyDirectory,(New-PrivateDirectorySecurity))
    Assert-PrivateDirectory $copyDirectory
    $marker=Join-Path $copyDirectory 'copy-info.json'
    [IO.File]::WriteAllText($marker,(@{schema=1;owner_sid=$userSid.Value} | ConvertTo-Json -Compress))
    $copyPath=Join-Path $copyDirectory 'identity'
    $fileSecurity=New-Object Security.AccessControl.FileSecurity
    $fileSecurity.SetOwner($userSid)
    $fileSecurity.SetAccessRuleProtection($true,$false)
    [void]$fileSecurity.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($userSid,[Security.AccessControl.FileSystemRights]::FullControl,[Security.AccessControl.AccessControlType]::Allow)))
    $outputStream=New-Object IO.FileStream($copyPath,[IO.FileMode]::CreateNew,[Security.AccessControl.FileSystemRights]::Write,[IO.FileShare]::None,4096,[IO.FileOptions]::None,$fileSecurity)
    $inputStream=[IO.File]::OpenRead($source.FullName)
    $inputStream.CopyTo($outputStream)
    $inputStream.Dispose();$inputStream=$null
    $outputStream.Dispose();$outputStream=$null
    $acl=[IO.File]::GetAccessControl($copyPath)
    $rules=$acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])
    if(-not $acl.AreAccessRulesProtected -or $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $userSid.Value -or
       $rules.Count -ne 1 -or $rules[0].IdentityReference.Value -ne $userSid.Value -or
       $rules[0].FileSystemRights -ne [Security.AccessControl.FileSystemRights]::FullControl){throw 'Private-copy ACL verification failed.'}
    $after=Get-Item -LiteralPath $source.FullName -Force
    if((Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash -ne $beforeHash -or
       (Get-Acl -LiteralPath $source.FullName).Sddl -ne $beforeAcl -or $after.LastWriteTimeUtc.Ticks -ne $beforeWrite -or
       (Get-FileHash -LiteralPath $copyPath -Algorithm SHA256).Hash -ne $beforeHash){throw 'Source changed during copying or bytes did not match.'}
    @{copy_path=$copyPath;cleanup_directory=$copyDirectory;acl_verified=$true;source_unchanged=$true} | ConvertTo-Json -Compress
} catch {
    if($inputStream){$inputStream.Dispose()}
    if($outputStream){$outputStream.Dispose()}
    if($copyDirectory -and [IO.Directory]::Exists($copyDirectory)){
        try {Remove-PrivateCopy $copyDirectory} catch { }
    }
    throw
}
