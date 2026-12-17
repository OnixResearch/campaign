let NonEmpty = std.contract.from_predicate (fun value =>
  std.is_string value && std.string.length value > 0
) in
let Blake3Hex = std.contract.from_predicate (fun value =>
  std.is_string value && std.string.is_match "^[0-9a-f]{64}$" value
) in
let VendoredFile = {
  source_path | NonEmpty,
  destination_path | NonEmpty,
  digest_blake3 | Blake3Hex,
} in
{
  source = {
    repository = "github:OnixResearch/cairn",
    revision = "66c622e8049aa6d77bfe1e0a85fea7f80dcb0466",
    flake_reference = "github:OnixResearch/cairn/66c622e8049aa6d77bfe1e0a85fea7f80dcb0466",
    nar_hash = "sha256-MkHf9IjSnlTQnTRlVrMZ7HMea0fRdJV9QYFd7rD4tUY=",
  },
  owner_grant = "OnixResearch source reuse authorized for Campaign lifecycle policy pinning.",
  copied_files = [
    {
      source_path = "cairn-policy/contracts.ncl",
      destination_path = "cairn-policy/contracts.ncl",
      digest_blake3 = "535a946cff5ccc3b9dc99b2486c369d781020a658d210600ff0fdf5c9b1cc659",
    },
    {
      source_path = "cairn-policy/default.ncl",
      destination_path = "cairn-policy/default.ncl",
      digest_blake3 = "04a075e68d0dad44769172852af61129789f56e9b008e624bed2cc7d398e0225",
    },
    {
      source_path = "cairn-policy/generated/cairn-policy.json",
      destination_path = "cairn-policy/generated/cairn-policy.json",
      digest_blake3 = "530da10ad3dce1a653de20f38aeee28d90d5d0924b3f5a1586b6e518cf9697c4",
    },
    {
      source_path = "cairn-policy/lifecycle-store-contracts.ncl",
      destination_path = "cairn-policy/lifecycle-store-contracts.ncl",
      digest_blake3 = "cfa0842a93d34d87db473c5f3a26b2e6b8285bf4d0fffc6bc9ffc54c77f32b99",
    },
    {
      source_path = "cairn-policy/nominal-evidence-identities.ncl",
      destination_path = "cairn-policy/nominal-evidence-identities.ncl",
      digest_blake3 = "6e4798683072695e0c06feb2ceac31d9aa9fa74f6821c048c875dfe5b4c92b6c",
    },
  ] | Array VendoredFile,
}
