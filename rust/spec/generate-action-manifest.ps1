param(
  [string]$OutputPath = (Join-Path $PSScriptRoot "home-actions.json")
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$workspace = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$sourceRoot = Join-Path $workspace "sweethome3d-code-r9047-trunk\SweetHome3D\src"
$homeViewPath = Join-Path $sourceRoot "com\eteks\sweethome3d\viewcontroller\HomeView.java"
$homePanePath = Join-Path $sourceRoot "com\eteks\sweethome3d\swing\HomePane.java"
$propertiesPath = Join-Path $sourceRoot "com\eteks\sweethome3d\swing\package.properties"
$resourceActionPath = Join-Path $sourceRoot "com\eteks\sweethome3d\swing\ResourceAction.java"
$controllerActionPath = Join-Path $sourceRoot "com\eteks\sweethome3d\swing\ControllerAction.java"

foreach ($path in @($homeViewPath, $homePanePath, $propertiesPath, $resourceActionPath, $controllerActionPath)) {
  if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
    throw "Required source file not found: $path"
  }
}

function Get-RelativeSourcePath([string]$path) {
  return $path.Substring($workspace.Length + 1).Replace("\", "/")
}

function New-SourceRef([string]$path, [int]$line) {
  return [ordered]@{
    file = Get-RelativeSourcePath $path
    line = $line
  }
}

function ConvertFrom-JavaPropertyEscape([string]$text) {
  $result = [System.Text.StringBuilder]::new()
  for ($i = 0; $i -lt $text.Length; $i++) {
    $character = $text[$i]
    if ($character -ne '\') {
      [void]$result.Append($character)
      continue
    }

    if ($i + 1 -ge $text.Length) {
      [void]$result.Append('\')
      continue
    }

    $i++
    $escaped = $text[$i]
    switch ($escaped) {
      't' { [void]$result.Append("`t") }
      'n' { [void]$result.Append("`n") }
      'r' { [void]$result.Append("`r") }
      'f' { [void]$result.Append("`f") }
      'u' {
        if ($i + 4 -ge $text.Length) {
          throw "Incomplete Java Unicode escape in: $text"
        }
        $hex = $text.Substring($i + 1, 4)
        [void]$result.Append([char][Convert]::ToInt32($hex, 16))
        $i += 4
      }
      default { [void]$result.Append($escaped) }
    }
  }
  return $result.ToString()
}

function Find-UnescapedSeparator([string]$line) {
  $escaped = $false
  for ($i = 0; $i -lt $line.Length; $i++) {
    $character = $line[$i]
    if ($escaped) {
      $escaped = $false
    } elseif ($character -eq '\') {
      $escaped = $true
    } elseif ($character -eq '=' -or $character -eq ':') {
      return $i
    }
  }
  return -1
}

function Read-JavaProperties([string]$path) {
  $physicalLines = Get-Content -LiteralPath $path
  $logicalLines = [System.Collections.Generic.List[object]]::new()
  $buffer = ""
  $startLine = 0

  for ($index = 0; $index -lt $physicalLines.Count; $index++) {
    $part = [string]$physicalLines[$index]
    if ($buffer.Length -eq 0) {
      $startLine = $index + 1
    } else {
      $part = $part.TrimStart()
    }
    $buffer += $part

    $trailingSlashes = 0
    for ($j = $buffer.Length - 1; $j -ge 0 -and $buffer[$j] -eq '\'; $j--) {
      $trailingSlashes++
    }
    if (($trailingSlashes % 2) -eq 1) {
      $buffer = $buffer.Substring(0, $buffer.Length - 1)
      continue
    }

    $trimmed = $buffer.TrimStart()
    if ($trimmed.Length -gt 0 -and -not $trimmed.StartsWith('#') -and -not $trimmed.StartsWith('!')) {
      $separator = Find-UnescapedSeparator $buffer
      if ($separator -ge 0) {
        $key = ConvertFrom-JavaPropertyEscape ($buffer.Substring(0, $separator).Trim())
        $value = ConvertFrom-JavaPropertyEscape ($buffer.Substring($separator + 1).TrimStart())
        $logicalLines.Add([ordered]@{ key = $key; value = $value; line = $startLine })
      }
    }
    $buffer = ""
  }

  if ($buffer.Length -ne 0) {
    throw "Unterminated continuation in $path at line $startLine"
  }
  return $logicalLines
}

function Get-MethodSpan([string[]]$lines, [string]$startPattern) {
  $start = -1
  for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $startPattern) {
      $start = $i
      break
    }
  }
  if ($start -lt 0) {
    throw "Java method not found: $startPattern"
  }

  $depth = 0
  $opened = $false
  for ($i = $start; $i -lt $lines.Count; $i++) {
    $opens = ([regex]::Matches($lines[$i], '\{')).Count
    $closes = ([regex]::Matches($lines[$i], '\}')).Count
    if ($opens -gt 0) {
      $opened = $true
    }
    $depth += $opens - $closes
    if ($opened -and $depth -eq 0) {
      return [ordered]@{ start = $start; end = $i }
    }
  }
  throw "Unterminated Java method: $startPattern"
}

function Find-LineInSpan([string[]]$lines, $span, [string]$pattern) {
  for ($i = $span.start; $i -le $span.end; $i++) {
    if ($lines[$i] -match $pattern) {
      return $i + 1
    }
  }
  throw "Pattern '$pattern' not found in method at line $($span.start + 1)"
}

$homeViewLines = @(Get-Content -LiteralPath $homeViewPath)
$homeViewText = $homeViewLines -join "`n"
$enumMatch = [regex]::Match($homeViewText, '(?s)public\s+enum\s+ActionType\s*\{(.*?)\}')
if (-not $enumMatch.Success) {
  throw "HomeView.ActionType enum not found"
}
$actionIds = @([regex]::Matches($enumMatch.Groups[1].Value, '\b[A-Z][A-Z0-9_]*\b') | ForEach-Object { $_.Value })
if ($actionIds.Count -ne 158) {
  throw "Expected 158 HomeView.ActionType constants, found $($actionIds.Count)"
}
if (($actionIds | Select-Object -Unique).Count -ne $actionIds.Count) {
  throw "HomeView.ActionType contains duplicate constants"
}

$actionIdSet = @{}
foreach ($id in $actionIds) { $actionIdSet[$id] = $true }

$actionEnumLines = @{}
foreach ($id in $actionIds) {
  for ($i = 0; $i -lt $homeViewLines.Count; $i++) {
    if ($homeViewLines[$i] -match ("\b" + [regex]::Escape($id) + "\b")) {
      $actionEnumLines[$id] = $i + 1
      break
    }
  }
  if (-not $actionEnumLines.ContainsKey($id)) {
    throw "No source line found for enum constant $id"
  }
}

$properties = Read-JavaProperties $propertiesPath
$propertyIndex = @{}
foreach ($property in $properties) {
  $propertyIndex[$property.key] = $property
}

function Get-PropertyRecord([string]$key) {
  if (-not $propertyIndex.ContainsKey($key)) { return $null }
  $property = $propertyIndex[$key]
  return [ordered]@{
    value = $property.value
    source = New-SourceRef $propertiesPath $property.line
  }
}

function Get-MenuName([string]$menuId) {
  $property = Get-PropertyRecord "HomePane.$menuId.Name"
  if ($null -eq $property) {
    throw "Missing English menu name for HomePane.$menuId"
  }
  return $property.value
}

$homePaneLines = @(Get-Content -LiteralPath $homePanePath)
$homePaneText = $homePaneLines -join "`n"
$menuEnumMatch = [regex]::Match($homePaneText, '(?s)private\s+enum\s+MenuActionType\s*\{(.*?)\}')
if (-not $menuEnumMatch.Success) {
  throw "HomePane.MenuActionType enum not found"
}
$menuIds = @([regex]::Matches($menuEnumMatch.Groups[1].Value, '\b[A-Z][A-Z0-9_]*\b') | ForEach-Object { $_.Value })
$menuDefinitions = [System.Collections.Generic.List[object]]::new()
foreach ($menuId in $menuIds) {
  $enumLine = 0
  for ($i = 0; $i -lt $homePaneLines.Count; $i++) {
    if ($homePaneLines[$i] -match ("\b" + [regex]::Escape($menuId) + "\b")) {
      $enumLine = $i + 1
      break
    }
  }
  $menuDefinitions.Add([ordered]@{
    id = $menuId
    enum_source = New-SourceRef $homePanePath $enumLine
    name = Get-PropertyRecord "HomePane.$menuId.Name"
    mnemonic_key = Get-PropertyRecord "HomePane.$menuId.MnemonicKey"
    small_icon = Get-PropertyRecord "HomePane.$menuId.SmallIcon"
  })
}
$placementsByAction = @{}
foreach ($id in $actionIds) {
  $placementsByAction[$id] = [System.Collections.Generic.List[object]]::new()
}

function Add-Placement([string]$id, $placement) {
  if (-not $actionIdSet.ContainsKey($id)) {
    throw "Placement references unknown action $id"
  }
  $placementsByAction[$id].Add($placement)
}

$menuSpan = Get-MethodSpan $homePaneLines 'private\s+JMenuBar\s+createMenuBar\('
$menuVariables = [ordered]@{
  fileMenu = @(Get-MenuName 'FILE_MENU')
  editMenu = @(Get-MenuName 'EDIT_MENU')
  furnitureMenu = @(Get-MenuName 'FURNITURE_MENU')
  planMenu = @(Get-MenuName 'PLAN_MENU')
  preview3DMenu = @(Get-MenuName 'VIEW_3D_MENU')
  helpMenu = @(Get-MenuName 'HELP_MENU')
}
$menuOrders = @{}
foreach ($variable in $menuVariables.Keys) { $menuOrders[$variable] = 0 }

for ($i = $menuSpan.start; $i -le $menuSpan.end; $i++) {
  $line = $homePaneLines[$i]
  if ($line -notmatch 'add(?<toggle>Toggle)?ActionToMenu\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)') {
    continue
  }
  $id = $Matches.id
  $isToggle = $Matches.ContainsKey('toggle') -and [bool]$Matches['toggle']
  foreach ($variable in $menuVariables.Keys) {
    if ($line -match (',\s*' + [regex]::Escape($variable) + '\s*\);')) {
      $menuOrders[$variable]++
      $condition = $null
      switch ($id) {
        'NEW_HOME_FROM_EXAMPLE' { $condition = 'preferences.getHomeExamples().size() > 0' }
        'PRINT_TO_PDF' { $condition = '!OperatingSystem.isMacOSX()' }
        'PREFERENCES' { $condition = '!OperatingSystem.isMacOSX() || !apple.laf.useScreenMenuBar' }
        'ABOUT' { $condition = '!OperatingSystem.isMacOSX() || !apple.laf.useScreenMenuBar' }
        'EXIT' { $condition = '!OperatingSystem.isMacOSX() || !apple.laf.useScreenMenuBar' }
      }
      $containerCondition = $null
      if ($variable -eq 'planMenu') {
        $containerCondition = 'controller.getPlanController().getView() != null'
      } elseif ($variable -eq 'preview3DMenu') {
        $containerCondition = 'controller.getHomeController3D().getView() != null'
      }
      Add-Placement $id ([ordered]@{
        surface = 'main_menu'
        menu_path = $menuVariables[$variable]
        source_call_order = $menuOrders[$variable]
        presentation = $(if ($isToggle) { 'toggle' } else { 'action' })
        condition = $condition
        container_condition = $containerCondition
        source = New-SourceRef $homePanePath ($i + 1)
      })
      break
    }
  }
}

function Add-SubmenuActions([string]$methodPattern, [string[]]$menuPath, [string]$callPattern, [string]$presentation) {
  $span = Get-MethodSpan $homePaneLines $methodPattern
  $order = 0
  for ($i = $span.start; $i -le $span.end; $i++) {
    if ($homePaneLines[$i] -match $callPattern) {
      $order++
      $itemPresentation = $presentation
      if ($presentation -eq 'action_or_toggle') {
        $itemPresentation = $(if ($Matches.ContainsKey('toggle') -and [bool]$Matches['toggle']) { 'toggle' } else { 'action' })
      }
      $containerCondition = $(if ($menuPath[0] -eq (Get-MenuName 'PLAN_MENU')) { 'controller.getPlanController().getView() != null' } else { $null })
      Add-Placement $Matches.id ([ordered]@{
        surface = 'main_menu'
        menu_path = $menuPath
        source_call_order = $order
        presentation = $itemPresentation
        condition = $null
        container_condition = $containerCondition
        source = New-SourceRef $homePanePath ($i + 1)
      })
    }
  }
  return $span
}

$furnitureName = Get-MenuName 'FURNITURE_MENU'
$planName = Get-MenuName 'PLAN_MENU'
$view3DName = Get-MenuName 'VIEW_3D_MENU'
$sortSpan = Add-SubmenuActions 'private\s+JMenu\s+createFurnitureSortMenu\(' @($furnitureName, (Get-MenuName 'SORT_HOME_FURNITURE_MENU')) 'addActionToMap\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)' 'radio'
$sortDescendingLine = Find-LineInSpan $homePaneLines $sortSpan 'ActionType\.SORT_HOME_FURNITURE_BY_DESCENDING_ORDER'
Add-Placement 'SORT_HOME_FURNITURE_BY_DESCENDING_ORDER' ([ordered]@{
  surface = 'main_menu'
  menu_path = @($furnitureName, (Get-MenuName 'SORT_HOME_FURNITURE_MENU'))
  source_call_order = 24
  presentation = 'check'
  condition = 'action name resource is non-null'
  container_condition = $null
  source = New-SourceRef $homePanePath $sortDescendingLine
})

[void](Add-SubmenuActions 'private\s+JMenu\s+createFurnitureDisplayPropertyMenu\(' @($furnitureName, (Get-MenuName 'DISPLAY_HOME_FURNITURE_PROPERTY_MENU')) 'addActionToMap\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)' 'check')
[void](Add-SubmenuActions 'private\s+JMenu\s+createTextStyleMenu\(' @($planName, (Get-MenuName 'MODIFY_TEXT_STYLE')) 'add(?:(?<toggle>Toggle))?ActionToMenu\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)' 'action_or_toggle')

$levelsSpan = Get-MethodSpan $homePaneLines 'private\s+JMenu\s+createLevelsMenu\('
$levelOrder = 0
for ($i = $levelsSpan.start; $i -le $levelsSpan.end; $i++) {
  if ($homePaneLines[$i] -match 'addActionToMenu\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)') {
    $levelOrder++
    Add-Placement $Matches.id ([ordered]@{
      surface = 'main_menu'
      menu_path = @($planName, (Get-MenuName 'LEVELS_MENU'))
      source_call_order = $levelOrder
      presentation = 'action'
      condition = $null
      container_condition = 'controller.getPlanController().getView() != null'
      source = New-SourceRef $homePanePath ($i + 1)
    })
  }
}

function Add-DynamicPair([string]$methodPattern, [string]$firstId, [string]$secondId, [string]$surface, [string[]]$menuPath, [string]$betweenAfter, [string]$betweenBefore, [string]$condition) {
  $span = Get-MethodSpan $homePaneLines $methodPattern
  foreach ($id in @($firstId, $secondId)) {
    $line = Find-LineInSpan $homePaneLines $span ("ActionType\." + [regex]::Escape($id))
    $placement = [ordered]@{
      surface = $surface
      menu_path = $(if ($surface -eq 'main_menu') { ,@($menuPath) } else { $null })
      source_call_order = $null
      presentation = 'dynamic_alternative'
      condition = $condition
      container_condition = $(if ($surface -eq 'main_menu' -and $menuPath[0] -eq (Get-MenuName 'PLAN_MENU')) {
          'controller.getPlanController().getView() != null'
        } elseif ($surface -eq 'main_menu' -and $menuPath[0] -eq (Get-MenuName 'VIEW_3D_MENU')) {
          'controller.getHomeController3D().getView() != null'
        } else { $null })
      dynamic_slot = [ordered]@{ after = $betweenAfter; before = $betweenBefore }
      source = New-SourceRef $homePanePath $line
    }
    Add-Placement $id $placement
  }
}

Add-DynamicPair 'private\s+JMenuItem\s+createLockUnlockBasePlanMenuItem\(' 'LOCK_BASE_PLAN' 'UNLOCK_BASE_PLAN' 'main_menu' @($planName) 'CREATE_LABELS' 'FLIP_HORIZONTALLY' 'selected alternative depends on home.isBasePlanLocked()'
Add-DynamicPair 'private\s+JMenuItem\s+createImportModifyBackgroundImageMenuItem\(' 'IMPORT_BACKGROUND_IMAGE' 'MODIFY_BACKGROUND_IMAGE' 'main_menu' @($planName) 'MODIFY_TEXT_STYLE submenu' 'HIDE_BACKGROUND_IMAGE/SHOW_BACKGROUND_IMAGE slot' 'selected alternative depends on whether the selected level has a background image'
Add-DynamicPair 'private\s+JMenuItem\s+createHideShowBackgroundImageMenuItem\(' 'HIDE_BACKGROUND_IMAGE' 'SHOW_BACKGROUND_IMAGE' 'main_menu' @($planName) 'IMPORT_BACKGROUND_IMAGE/MODIFY_BACKGROUND_IMAGE slot' 'DELETE_BACKGROUND_IMAGE' 'selected alternative depends on background image visibility'
Add-DynamicPair 'private\s+JMenuItem\s+createMakeLevelUnviewableViewableMenuItem\(' 'MAKE_LEVEL_UNVIEWABLE' 'MAKE_LEVEL_VIEWABLE' 'main_menu' @($planName, (Get-MenuName 'LEVELS_MENU')) 'ADD_LEVEL_AT_SAME_ELEVATION' 'MAKE_LEVEL_ONLY_VIEWABLE_ONE' 'selected alternative depends on selected level viewability'
Add-DynamicPair 'private\s+JMenuItem\s+createAttachDetach3DViewMenuItem\(' 'DETACH_3D_VIEW' 'ATTACH_3D_VIEW' 'main_menu' @($view3DName) 'DELETE_POINTS_OF_VIEW' 'DISPLAY_ALL_LEVELS' 'selected alternative depends on whether the 3D view is attached'

$recentSpan = Get-MethodSpan $homePaneLines 'protected\s+void\s+updateOpenRecentHomeMenu\('
$recentLine = Find-LineInSpan $homePaneLines $recentSpan 'ActionType\.DELETE_RECENT_HOMES'
Add-Placement 'DELETE_RECENT_HOMES' ([ordered]@{
  surface = 'main_menu'
  menu_path = @((Get-MenuName 'FILE_MENU'), (Get-MenuName 'OPEN_RECENT_HOME_MENU'))
  source_call_order = $null
  presentation = 'action'
  condition = 'open recent home menu exists; item is appended after runtime recent-home entries'
  container_condition = $null
  source = New-SourceRef $homePanePath $recentLine
})

$toolBarSpan = Get-MethodSpan $homePaneLines 'private\s+JToolBar\s+createToolBar\('
$toolBarOrder = 0
$toolBarSection = 0
for ($i = $toolBarSpan.start; $i -le $toolBarSpan.end; $i++) {
  $line = $homePaneLines[$i]
  if ($line -match 'toolBar\.addSeparator\(\)') {
    $toolBarSection++
  }
  if ($line -match 'add(?<toggle>Toggle)?ActionToToolBar\(ActionType\.(?<id>[A-Z][A-Z0-9_]*)') {
    $toolBarActionId = $Matches.id
    $isToggle = $Matches.ContainsKey('toggle') -and [bool]$Matches['toggle']
    $toolBarOrder++
    $condition = $null
    if ($toolBarActionId -eq 'PREFERENCES') { $condition = '!OperatingSystem.isMacOSX()' }
    Add-Placement $toolBarActionId ([ordered]@{
      surface = 'toolbar'
      menu_path = $null
      source_call_order = $toolBarOrder
      separator_group = $toolBarSection
      presentation = $(if ($isToggle) { 'toggle' } else { 'action' })
      condition = $condition
      container_condition = $null
      source = New-SourceRef $homePanePath ($i + 1)
    })
  }
}
Add-DynamicPair 'private\s+JComponent\s+createEnableDisableMagnetismButton\(' 'DISABLE_MAGNETISM' 'ENABLE_MAGNETISM' 'toolbar' @() 'ZOOM_OUT' 'CREATE_PHOTO' 'selected alternative depends on preferences.isMagnetismEnabled(); omitted on macOS screens narrower than 1024 px'

$resourceActionLines = @(Get-Content -LiteralPath $resourceActionPath)
$controllerActionLines = @(Get-Content -LiteralPath $controllerActionPath)
function Find-FirstLine([string[]]$lines, [string]$pattern) {
  for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $pattern) { return $i + 1 }
  }
  throw "Source evidence not found: $pattern"
}
$disabledDefaultEvidence = @(
  (New-SourceRef $resourceActionPath (Find-FirstLine $resourceActionLines 'this\(preferences,\s*resourceClass,\s*actionPrefix,\s*false\)')),
  (New-SourceRef $controllerActionPath (Find-FirstLine $controllerActionLines 'this\(preferences,\s*resourceClass,\s*actionPrefix,\s*false,'))
)

$actions = [System.Collections.Generic.List[object]]::new()
for ($ordinal = 0; $ordinal -lt $actionIds.Count; $ordinal++) {
  $id = $actionIds[$ordinal]
  $accelerators = [System.Collections.Generic.List[object]]::new()
  foreach ($variant in @('AcceleratorKey', 'AcceleratorKey.Linux', 'AcceleratorKey.Mac OS X')) {
    $record = Get-PropertyRecord "HomePane.$id.$variant"
    if ($null -ne $record) {
      $platform = if ($variant -eq 'AcceleratorKey') { 'default' } else { $variant.Substring('AcceleratorKey.'.Length) }
      $accelerators.Add([ordered]@{ platform = $platform; value = $record.value; source = $record.source })
    }
  }

  $resources = [ordered]@{
    name = Get-PropertyRecord "HomePane.$id.Name"
    popup_name = Get-PropertyRecord "HomePane.$id.Popup"
    short_description = Get-PropertyRecord "HomePane.$id.ShortDescription"
    long_description = Get-PropertyRecord "HomePane.$id.LongDescription"
    mnemonic_key = Get-PropertyRecord "HomePane.$id.MnemonicKey"
    small_icon = Get-PropertyRecord "HomePane.$id.SmallIcon"
    toolbar_icon = Get-PropertyRecord "HomePane.$id.ToolBarIcon"
    accelerators = $accelerators
  }

  $actions.Add([ordered]@{
    id = $id
    enum_ordinal = $ordinal
    enum_source = New-SourceRef $homeViewPath $actionEnumLines[$id]
    enabled_at_construction = $false
    resources = $resources
    placements = $placementsByAction[$id]
  })
}

$manifest = [ordered]@{
  schema_version = 1
  source_snapshot = 'SourceForge SVN trunk r9047 (Sweet Home 3D 7.5 source snapshot)'
  generated_from = @(
    (Get-RelativeSourcePath $homeViewPath),
    (Get-RelativeSourcePath $propertiesPath),
    (Get-RelativeSourcePath $homePanePath),
    (Get-RelativeSourcePath $resourceActionPath),
    (Get-RelativeSourcePath $controllerActionPath)
  )
  action_count = $actions.Count
  enabled_at_construction_default = [ordered]@{
    value = $false
    note = 'HomePane action factories use the disabled ResourceAction and ControllerAction constructors. Controllers enable actions later according to state.'
    source = $disabledDefaultEvidence
  }
  placement_scope = 'Main application menu and toolbar declarations only; context popups are deliberately excluded.'
  menu_definitions = $menuDefinitions
  known_gaps = @(
    'Runtime-generated recent-home, stored-camera, furniture-additional-property, and plug-in actions are not HomeView.ActionType constants and are not listed.',
    'Context popup placements are outside this manifest scope.',
    'source_call_order is the order of statically named calls within a menu path. Separators, runtime insertions, and dynamic-alternative slots are represented by conditions or anchors rather than absolute rendered indices.',
    'enabled_at_construction is exact, but runtime enabled state is controller- and selection-dependent and is not inferred here.'
  )
  actions_without_scoped_placement = @($actions | Where-Object { $_.placements.Count -eq 0 } | ForEach-Object { $_.id })
  actions = $actions
}

$json = $manifest | ConvertTo-Json -Depth 20
$normalizedJson = $json.Replace("`r`n", "`n") + "`n"
[System.IO.File]::WriteAllText($OutputPath, $normalizedJson, [System.Text.UTF8Encoding]::new($false))

$parsed = Get-Content -Raw -LiteralPath $OutputPath | ConvertFrom-Json
if ($parsed.action_count -ne 158 -or $parsed.actions.Count -ne 158) {
  throw "Generated manifest validation failed: expected 158 actions"
}
for ($ordinal = 0; $ordinal -lt $parsed.actions.Count; $ordinal++) {
  if ($parsed.actions[$ordinal].enum_ordinal -ne $ordinal -or $parsed.actions[$ordinal].id -ne $actionIds[$ordinal]) {
    throw "Generated manifest order validation failed at ordinal $ordinal"
  }
}

Write-Output "Generated $OutputPath with 158 actions."
