# frozen_string_literal: true

require 'yaml'

def references(document)
  if document.key?('jobs')
    document.fetch('jobs').values.flat_map { |job| [job, *job.fetch('steps', [])] }
  else
    document.fetch('runs').fetch('steps', [])
  end.filter_map { |entry| entry['uses'] }
end

files = ARGV.empty? ? Dir['.github/{workflows/*,actions/**/action}.{yaml,yml}'] : ARGV
abort 'No workflows found' if files.empty?
invalid = []
count = 0
files.each do |path|
  references(YAML.safe_load(File.read(path), aliases: true)).each do |ref|
    next if ref.start_with?('./')

    count += 1
    invalid << "#{path}: #{ref}" unless ref.match?(/\A[^@\s]+@[a-f0-9]{40}\z/)
  end
end
abort "Pin external actions to a commit SHA:\n#{invalid.join("\n")}" unless invalid.empty?
puts "Verified #{count} external action references across #{files.size} files"
