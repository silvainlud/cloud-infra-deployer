package eu.silvain.deployer.keycloak;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.stream.Collectors;
import org.jboss.logging.Logger;
import org.keycloak.models.ClientModel;
import org.keycloak.models.ClientSessionContext;
import org.keycloak.models.GroupModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.ProtocolMapperModel;
import org.keycloak.models.RoleModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserSessionModel;
import org.keycloak.protocol.oidc.mappers.AbstractOIDCProtocolMapper;
import org.keycloak.protocol.oidc.mappers.OIDCAccessTokenMapper;
import org.keycloak.protocol.oidc.mappers.OIDCAttributeMapperHelper;
import org.keycloak.protocol.oidc.mappers.OIDCIDTokenMapper;
import org.keycloak.protocol.oidc.mappers.UserInfoTokenMapper;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.representations.IDToken;

/**
 * Mapper OIDC « droits du deployer » : ajoute au jeton le claim {@code deployer_acces}, qui associe pour <em>chaque</em>
 * groupe de l'utilisateur son périmètre et ses rôles de client (contrat v1 : {@link AccessClaimBuilder}).
 *
 * <p>Les mappers standard ne conservent pas ce lien groupe → (périmètre, rôles) ; ce mapper le calcule à chaque émission de
 * jeton, donc à chaque renouvellement. Sécurité : seuls les groupes <em>directement</em> membres de l'utilisateur sont lus
 * (aucune appartenance héritée, aucun rôle composite), et seuls les rôles du client configuré sont transmis. Les attributs
 * de l'<em>utilisateur</em> ne sont jamais lus : un utilisateur ne peut pas s'ajouter de droits.
 */
public class DeployerAccessMapper extends AbstractOIDCProtocolMapper
        implements OIDCAccessTokenMapper, OIDCIDTokenMapper, UserInfoTokenMapper {

    private static final Logger LOG = Logger.getLogger(DeployerAccessMapper.class);
    public static final String PROVIDER_ID = "deployer-access-mapper";
    static final String CONFIG_CLIENT = "deployer.client.id";

    private static final List<ProviderConfigProperty> CONFIG = new ArrayList<>();

    static {
        ProviderConfigProperty client = new ProviderConfigProperty();
        client.setName(CONFIG_CLIENT);
        client.setLabel("Client du deployer");
        client.setHelpText("clientId du client Keycloak dont les rôles sont transmis (les rôles d'un autre client sont ignorés).");
        client.setType(ProviderConfigProperty.STRING_TYPE);
        client.setRequired(true);
        CONFIG.add(client);
        OIDCAttributeMapperHelper.addIncludeInTokensConfig(CONFIG, DeployerAccessMapper.class);
    }

    @Override
    public String getDisplayCategory() {
        return TOKEN_MAPPER_CATEGORY;
    }

    @Override
    public String getDisplayType() {
        return "Deployer – droits par périmètre";
    }

    @Override
    public String getHelpText() {
        return "Ajoute le claim " + AccessClaimBuilder.CLAIM + " : pour chaque groupe de droits, son périmètre et ses rôles.";
    }

    @Override
    public List<ProviderConfigProperty> getConfigProperties() {
        return CONFIG;
    }

    @Override
    public String getId() {
        return PROVIDER_ID;
    }

    @Override
    protected void setClaim(IDToken token, ProtocolMapperModel mappingModel, UserSessionModel userSession,
                            KeycloakSession keycloakSession, ClientSessionContext clientSessionCtx) {
        String clientId = mappingModel.getConfig() == null ? null : mappingModel.getConfig().get(CONFIG_CLIENT);
        Map<String, Object> claim;
        try {
            claim = AccessClaimBuilder.build(groupsOf(userSession.getUser(), keycloakSession, clientId));
        } catch (RuntimeException e) {
            // Jamais de droits partiels ni inventés : claim vide (aucun groupe) et erreur journalisée sans donnée sensible.
            LOG.errorf("deployer_acces : calcul impossible (%s)", e.getClass().getSimpleName());
            claim = AccessClaimBuilder.build(List.of());
        }
        token.getOtherClaims().put(AccessClaimBuilder.CLAIM, claim);
    }

    private static List<AccessClaimBuilder.GroupData> groupsOf(UserModel user, KeycloakSession session, String clientId) {
        if (clientId == null || clientId.isBlank()) {
            throw new IllegalStateException("client non configuré");
        }
        ClientModel client = session.getContext().getRealm().getClientByClientId(clientId);
        if (client == null) {
            throw new IllegalStateException("client introuvable");
        }
        // getGroupsStream() : appartenances directes de l'utilisateur, sans groupes parents.
        return user.getGroupsStream().map(g -> toData(g, client)).collect(Collectors.toList());
    }

    private static AccessClaimBuilder.GroupData toData(GroupModel group, ClientModel client) {
        // getRoleMappingsStream() : rôles affectés directement au groupe (pas les composites, pas ceux du parent).
        List<String> roles = group.getRoleMappingsStream()
            .filter(RoleModel::isClientRole)
            .filter(r -> client.getId().equals(r.getContainerId()))
            .map(RoleModel::getName)
            .collect(Collectors.toList());
        return new AccessClaimBuilder.GroupData(group.getId(), group.getName(), group.getAttributes(), roles);
    }
}
