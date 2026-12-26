# GitHub pull request previews

Use a host with Docker Engine 28 or later and an existing private directory reserved for previews of
the repository. Install an authenticated GitHub CLI with `gh attestation verify`
available on the host. The account only needs to read the repository's pull
requests and attestations. Configure registry access for the host's Docker
account if the image is private.

Have GitHub Actions build a preview image whenever a same-repository PR head
changes. Build from the branch commit itself. A push workflow on the branch
provides that commit as the provenance source. Use a build environment with
preview-only settings. Publish the image and use GitHub artifact attestations
with the released image name and digest as the subject. Use the image's OCI
digest that your build job reports.

```sh
orcargo preview verify example/site 42
orcargo preview start example/site 42 \
  --directory /srv/site-previews \
  --image ghcr.io/example/site@sha256:<image-digest> \
  --port 8080
```

Replace `<image-digest>` with the build's 64-digit hex digest. Orcargo checks
the PR against GitHub, verifies that the image is attested for its current
head, and checks the head again immediately before applying the preview.
It prints the URL allocated by Docker on the host's `127.0.0.1`. To reach a
remote preview, use an SSH local forward to that loopback port.

Each PR has its own Compose project and internal Docker network. A Caddy
container relays HTTP from the loopback port into that network. Orcargo starts
the app without mounting host files or injecting the settings of other stacks.
A subsequent build updates that PR's project.

From a trusted controller, run the following when GitHub sends a
`pull_request.closed` event. Give the controller access to the preview host
only. The command checks that GitHub reports the PR closed before removing its
containers and disabling the URL. The directory, generated definition and
history remain available.

```sh
orcargo preview close example/site 42 --directory /srv/site-previews
```

For example, a GitHub Actions workflow on the default branch can run the close
command on a dedicated preview controller. This job runs the installed
Orcargo and never checks out the PR's code.

```yaml
name: Close preview
on:
  pull_request_target:
    types: [closed]
permissions:
  pull-requests: read
jobs:
  close:
    if: ${{ github.event.pull_request.head.repo.full_name == github.repository }}
    runs-on: [self-hosted, preview-controller]
    env:
      GH_TOKEN: ${{ github.token }}
      PR_NUMBER: ${{ github.event.pull_request.number }}
    steps:
      - run: orcargo preview close "$GITHUB_REPOSITORY" "$PR_NUMBER" --directory /srv/site-previews
```

See [GitHub's container image attestation setup](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations#generating-build-provenance-for-container-images)
for the workflow permissions and the attestation step.
