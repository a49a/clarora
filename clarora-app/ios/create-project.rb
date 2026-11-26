# Run only when recreating the checked-in Xcode project: ruby create-project.rb
require 'xcodeproj'
Dir.chdir(__dir__)
project = Xcodeproj::Project.new('Clarora.xcodeproj')
target = project.new_target(:application, 'Clarora-iOS', :ios, '15.1')
target.product_reference.path = 'Clarora.app'
group = project.main_group.new_group('Clarora', 'Clarora')
%w[main.m AppDelegate.mm ClaroraModules.mm].each do |file|
  target.source_build_phase.add_file_reference(group.new_file(file))
end
%w[AppDelegate.h Info.plist Clarora.entitlements].each { |file| group.new_file(file) }
target.resources_build_phase.add_file_reference(group.new_file('Assets.xcassets'))
target.build_configurations.each do |config|
  config.build_settings.merge!({
    'ASSETCATALOG_COMPILER_APPICON_NAME' => 'AppIcon',
    'PRODUCT_BUNDLE_IDENTIFIER' => 'com.clarora.app',
    'PRODUCT_NAME' => 'Clarora',
    'INFOPLIST_FILE' => 'Clarora/Info.plist',
    'MARKETING_VERSION' => '0.2.1',
    'CURRENT_PROJECT_VERSION' => '2001',
    'TARGETED_DEVICE_FAMILY' => '1,2',
    'CODE_SIGN_STYLE' => 'Automatic',
    'CLANG_ENABLE_MODULES' => 'YES',
    'CLANG_ENABLE_OBJC_ARC' => 'YES',
    'OTHER_LDFLAGS' => ['$(inherited)', '-ObjC'],
    'ENABLE_USER_SCRIPT_SANDBOXING' => 'NO',
    'LD_RUNPATH_SEARCH_PATHS' => ['$(inherited)', '@executable_path/Frameworks'],
    'CODE_SIGN_ENTITLEMENTS' => 'Clarora/Clarora.entitlements'
  })
end

# Bilibili share target: the extension writes pending links into the App Group
# queue; the main app reads them from RNMobileVideoShare when it becomes active.
share_group = project.main_group.new_group('ClaroraShare', 'ClaroraShare')
share = project.new_target(:app_extension, 'ClaroraShare', :ios, '15.1')
share.source_build_phase.add_file_reference(share_group.new_file('ShareViewController.m'))
%w[Info.plist ClaroraShare.entitlements].each { |file| share_group.new_file(file) }
share.build_configurations.each do |config|
  config.build_settings.merge!({
    'PRODUCT_NAME' => 'ClaroraShare',
    'PRODUCT_BUNDLE_IDENTIFIER' => 'com.clarora.app.Share',
    'INFOPLIST_FILE' => 'ClaroraShare/Info.plist',
    'GENERATE_INFOPLIST_FILE' => 'NO',
    'CODE_SIGN_ENTITLEMENTS' => 'ClaroraShare/ClaroraShare.entitlements',
    'APPLICATION_EXTENSION_API_ONLY' => 'YES',
    'SKIP_INSTALL' => 'YES',
    'IPHONEOS_DEPLOYMENT_TARGET' => '15.1',
    'TARGETED_DEVICE_FAMILY' => '1,2',
    'MARKETING_VERSION' => '0.2.1',
    'CURRENT_PROJECT_VERSION' => '2001',
    'LD_RUNPATH_SEARCH_PATHS' => '$(inherited) @executable_path/Frameworks @executable_path/../../Frameworks',
    'ALWAYS_EMBED_SWIFT_STANDARD_LIBRARIES' => 'NO',
    'CLANG_ENABLE_MODULES' => 'YES',
    'CODE_SIGN_STYLE' => 'Automatic'
  })
end
framework = project.frameworks_group.new_file('System/Library/Frameworks/UniformTypeIdentifiers.framework')
framework.source_tree = 'SDKROOT'
share.frameworks_build_phase.add_file_reference(framework)
target.add_dependency(share)
embed = target.new_copy_files_build_phase('Embed App Extensions')
embed.symbol_dst_subfolder_spec = :plug_ins
embed_file = embed.add_file_reference(share.product_reference)
embed_file.settings = { 'ATTRIBUTES' => ['RemoveHeadersOnCopy'] }
phase = target.new_shell_script_build_phase('Bundle React Native code and images')
phase.shell_script = <<~'SH'
  set -e
  export REACT_NATIVE_PATH="${PROJECT_DIR}/../node_modules/react-native"
  WITH_ENVIRONMENT="$REACT_NATIVE_PATH/scripts/xcode/with-environment.sh"
  REACT_NATIVE_XCODE="$REACT_NATIVE_PATH/scripts/react-native-xcode.sh"
  /bin/sh "$WITH_ENVIRONMENT" "$REACT_NATIVE_XCODE"
SH
phase.always_out_of_date = '1'
project.save
scheme = Xcodeproj::XCScheme.new
scheme.add_build_target(target)
scheme.set_launch_target(target)
scheme.save_as(project.path, 'Clarora-iOS', true)
